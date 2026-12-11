use crate::collector::{trae, watcher};
use crate::daemon::{server::AppState, transcript};
use axum::{extract::State, http::StatusCode, Json};
use serde::Serialize;
use std::io::Read;
use std::{collections::BTreeMap, fs, io, path::PathBuf};

const AUTOMATIC_SAMPLE_BYTES: u64 = 512 * 1024;

#[derive(Default, Serialize)]
struct AgentSource {
    paths: usize,
    found: usize,
    inaccessible: usize,
    sessions: usize,
    status: &'static str,
    sample: Option<String>,
}

#[derive(Serialize)]
pub(crate) struct Report {
    enabled: bool,
    agents: BTreeMap<String, AgentSource>,
}

fn product(adapter: &str) -> &str {
    match adapter {
        "claude-history" => "claude-code",
        "trae-summary" => "trae",
        other => other,
    }
}

struct Sample {
    id: String,
    adapter: String,
    path: PathBuf,
    bytes: u64,
    indexed_dialogue: bool,
}

fn check_samples(row: &mut AgentSource, mut samples: Vec<Sample>) {
    samples.sort_by_key(|s| (s.adapter == "claude-history", !s.indexed_dialogue, s.bytes));
    let Some(first) = samples.first() else { return };
    row.sample = Some(first.id.clone());
    row.status = if first.indexed_dialogue {
        "indexed"
    } else {
        "unchecked"
    };
    // The automatic check is bounded. Large archives can be checked explicitly with the
    // normal paged transcript endpoint. Never send dialogue in the diagnostic response.
    for s in samples
        .iter()
        .filter(|s| s.bytes <= AUTOMATIC_SAMPLE_BYTES)
        .take(2)
    {
        if matches!(
            s.path.extension().and_then(|ext| ext.to_str()),
            Some("zst" | "zstd")
        ) {
            let decoded_bytes = fs::File::open(&s.path)
                .and_then(zstd::stream::read::Decoder::new)
                .and_then(|decoder| {
                    io::copy(
                        &mut decoder.take(AUTOMATIC_SAMPLE_BYTES + 1),
                        &mut io::sink(),
                    )
                });
            match decoded_bytes {
                Ok(count) if count <= AUTOMATIC_SAMPLE_BYTES => {}
                Ok(_) => continue,
                Err(_) => {
                    if s.id == first.id {
                        row.status = "failed";
                    }
                    continue;
                }
            }
        }
        let status = if s.adapter == "trae-summary" {
            (!trae::read_summaries(std::slice::from_ref(&s.path), &s.id).is_empty())
                .then_some("summary")
        } else {
            match transcript::load_visible(&s.adapter, &s.path, &s.id) {
                Ok(turns) if turns.iter().any(transcript::is_dialogue) => {
                    Some(if s.adapter == "claude-history" {
                        "partial"
                    } else {
                        "readable"
                    })
                }
                Ok(_) => None,
                Err(_) => {
                    if s.id == first.id {
                        row.status = "failed";
                    }
                    continue;
                }
            }
        };
        if let Some(status) = status {
            row.status = status;
            row.sample = Some(s.id.clone());
            return;
        }
        if s.id == first.id {
            row.status = "no_dialogue";
        }
    }
}

fn inspect(state: &AppState) -> anyhow::Result<Report> {
    let mut agents = BTreeMap::<String, AgentSource>::new();
    for (adapter, path) in watcher::source_roots(&state.cfg) {
        let a = agents.entry(product(&adapter).to_owned()).or_default();
        a.paths += 1;
        match fs::metadata(&path) {
            Ok(_) => a.found += 1,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(_) => a.inaccessible += 1,
        }
    }
    for row in agents.values_mut() {
        row.status = if row.found > 0 {
            "path_only"
        } else if row.inaccessible > 0 {
            "inaccessible"
        } else {
            "not_found"
        };
    }
    let mut groups = BTreeMap::<String, Vec<Sample>>::new();
    for (agent, id, sessions, indexed_dialogue) in state.store.source_report_samples()? {
        let row = agents.entry(agent.clone()).or_default();
        row.sessions = sessions;
        row.status = if row.inaccessible > 0 && row.found == 0 {
            "inaccessible"
        } else {
            "index_only"
        };
        let Some((adapter, path)) = transcript::local_source(state, &id) else {
            continue;
        };
        let Ok(meta) = fs::metadata(&path) else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let bytes = meta.len();
        groups.entry(agent).or_default().push(Sample {
            id,
            adapter,
            path,
            bytes,
            indexed_dialogue,
        });
    }
    for (agent, samples) in groups {
        if let Some(row) = agents.get_mut(&agent) {
            check_samples(row, samples);
        }
    }
    for agent in super::insights::agent_comment_authors() {
        let row = agents.entry(agent).or_default();
        if row.sessions == 0 && row.found == 0 && row.inaccessible == 0 {
            row.status = "mcp_only";
        }
    }
    Ok(Report {
        enabled: state.cfg.collector.enabled,
        agents,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn report_distinguishes_verified_archive_empty_archive_and_deferred_read() {
        let path =
            std::env::temp_dir().join(format!("amem-source-{}.jsonl.zst", ulid::Ulid::new()));
        let header = "{\"type\":\"session\",\"id\":\"probe\"}\n";
        let message = r#"{"type":"user/message","data":{"content":[{"type":"text","text":"Read this archived conversation"}]}}"#;
        let probe = |raw: String| {
            let archive = zstd::stream::encode_all(raw.as_bytes(), 1).unwrap();
            fs::write(&path, &archive).unwrap();
            let mut row = AgentSource::default();
            check_samples(
                &mut row,
                vec![Sample {
                    id: "dsh:probe".into(),
                    adapter: "dsh".into(),
                    path: path.clone(),
                    bytes: archive.len() as u64,
                    indexed_dialogue: true,
                }],
            );
            assert_eq!(row.sample.as_deref(), Some("dsh:probe"));
            row.status
        };
        assert_eq!(probe(format!("{header}{message}\n")), "readable");
        assert_eq!(probe(header.to_owned()), "no_dialogue");
        assert_eq!(
            probe(format!(
                "{header}{message}\n{}",
                " ".repeat(AUTOMATIC_SAMPLE_BYTES as usize)
            )),
            "indexed"
        );
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn a_trae_summary_is_never_reported_as_original_messages() {
        let dir = std::env::temp_dir().join(format!("amem-summary-{}", ulid::Ulid::new()));
        fs::create_dir(&dir).unwrap();
        let key = "0123456789abcdef01234567";
        let path = dir.join(format!("session_memory_{key}.jsonl"));
        fs::write(
            &path,
            r#"{"intent":"Read the summary","outcome":"Reviewed"}"#,
        )
        .unwrap();
        let mut row = AgentSource::default();
        check_samples(
            &mut row,
            vec![Sample {
                id: format!("trae:{key}"),
                adapter: "trae-summary".into(),
                bytes: fs::metadata(&path).unwrap().len(),
                path: path.clone(),
                indexed_dialogue: false,
            }],
        );
        assert_eq!(row.status, "summary");
        fs::remove_file(path).unwrap();
        fs::remove_dir(dir).unwrap();
    }
}

pub(crate) async fn read(
    State(state): State<AppState>,
) -> Result<Json<Report>, (StatusCode, &'static str)> {
    tokio::task::spawn_blocking(move || inspect(&state))
        .await
        .ok()
        .and_then(Result::ok)
        .map(Json)
        .ok_or((
            StatusCode::INTERNAL_SERVER_ERROR,
            "Could not check local conversation sources",
        ))
}
