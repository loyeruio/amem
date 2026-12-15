//! Extra paths are suggestions. The existing evidence reader still decides
//! visibility. Never fabricate synapses or issue a network request here.
use super::{handoff, review_hints, semantics, ProjectScope, SqliteStore};
use crate::engine::memory_scope::EXTRACTED_EVIDENCE_MARKER;
use crate::quality::{omit_context, redact};
use anyhow::Result;
use rusqlite::{params, OptionalExtension};
use std::collections::HashSet;

#[path = "project_seed_paths.rs"]
mod seed_paths;
#[path = "project_technical.rs"]
mod technical;

const WINDOW: usize = 24;
const MAX_EXCERPT: i64 = 8192;
const MAX_VECTOR: i64 = 65536;
pub(super) struct Bridge {
    pub id: String,
    pub kind: &'static str,
    pub label: String,
    pub via: Option<String>,
    pub text: String,
    pub basis: serde_json::Value,
}
struct Row {
    id: String,
    line: String,
    source: Option<String>,
    embedding: Option<(String, Vec<u8>)>,
}

fn excerpt(raw: Option<String>) -> Option<String> {
    let raw = raw?;
    let (_, part) = raw.split_once(EXTRACTED_EVIDENCE_MARKER)?;
    let part = part.trim();
    (part
        .chars()
        .filter(|c| c.is_alphanumeric())
        .take(24)
        .count()
        >= 24)
        .then(|| part.to_owned())
}
fn cosine(a: &Row, b: &Row) -> Option<f64> {
    let (left, x) = a.embedding.as_ref()?;
    let (right, y) = b.embedding.as_ref()?;
    if left != right || x.is_empty() || x.len() != y.len() || !x.len().is_multiple_of(4) {
        return None;
    }
    let (mut xy, mut xx, mut yy) = (0., 0., 0.);
    let (left_values, _) = x.as_chunks::<4>();
    let (right_values, _) = y.as_chunks::<4>();
    for (&a, &b) in left_values.iter().zip(right_values) {
        let a = f32::from_le_bytes(a) as f64;
        let b = f32::from_le_bytes(b) as f64;
        xy += a * b;
        xx += a * a;
        yy += b * b;
    }
    let score = xy / (xx * yy).sqrt();
    score.is_finite().then_some(score)
}
fn fact(line: &str) -> &str {
    let body = line.split_once("] F:").map_or(line, |(_, s)| s);
    body.split(" | ").next().unwrap_or(body)
}
// Exact multi-component application route. A common prefix such as
// /api/ or a route with a different final segment is not a match.
pub(super) fn same_route(a: &str, b: &str) -> bool {
    let split = |c: char| !c.is_ascii_alphanumeric() && !matches!(c, '/' | '_' | '-' | '.');
    fact(a).split(split).any(|s| {
        s.len() >= 12
            && s.starts_with('/')
            && s.ends_with('/')
            && !s.contains("//")
            && s.matches('/').count() >= 3
            && !s.contains("..")
            && fact(b).split(split).any(|t| t == s)
    })
}

fn bridge_eligible(text: &str, kind: &str) -> bool {
    technical::eligible(text, kind)
        || (kind == "same_excerpt" && seed_paths::join::observation(text))
}

pub(super) fn named_anchor(a: &str, b: &str) -> bool {
    a.split('「')
        .skip(1)
        .filter_map(|s| s.split_once('」'))
        .any(|(q, _)| {
            q.chars().filter(|c| c.is_alphanumeric()).count() >= 4
                && b.contains(&format!("「{q}」"))
        })
}

fn shared_phrase(a: &str, b: &str) -> bool {
    if same_route(a, b) {
        return true;
    }
    let (a, b) = (fact(a).to_lowercase(), fact(b).to_lowercase());
    // Preserve short quoted names and mixed-script phrases. An acronym
    // alone is too broad; require another contiguous word in both facts.
    if named_anchor(&a, &b) {
        return true;
    }
    let chars: Vec<_> = a.chars().take(320).collect();
    let token_separator = |c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '-';
    if a.split(token_separator).any(|w| {
        w.len() >= 3
            && w.bytes().any(|c| c.is_ascii_alphabetic())
            && b.split(token_separator).any(|v| v == w)
    }) && chars.windows(4).any(|s| {
        s.iter().all(|c| matches!(c, '一'..='鿿')) && b.contains(&s.iter().collect::<String>())
    }) {
        return true;
    }
    chars.windows(5).any(|s| {
        s.iter().all(|c| c.is_alphanumeric())
            && s.iter().any(|c| !c.is_ascii())
            && b.contains(&s.iter().collect::<String>())
    })
}
fn same_event(a: &Row, b: &Row) -> Option<&'static str> {
    if a.source.is_some() && a.source == b.source {
        return Some("same_excerpt");
    }
    if shared_phrase(&a.line, &b.line) {
        return Some("shared_phrase");
    }
    if cosine(a, b).is_some_and(|score| score >= 0.83) {
        return Some("stored_vector");
    }
    None
}
fn direct(parent: &str, rows: &[(String, String, serde_json::Value)], anchor: &str) -> Vec<Bridge> {
    let mut label = anchor;
    let mut via = None;
    if semantics::identifier(anchor) {
        let mut aliases = rows
            .iter()
            .filter_map(|(id, line, _)| semantics::rename(line, anchor).map(|new| (id, new)));
        let Some((id, new)) = aliases.next() else {
            return Vec::new();
        };
        if aliases.next().is_some()
            || !semantics::identifier(new)
            || rows
                .iter()
                .any(|(_, text, _)| semantics::rename(text, new).is_some())
        {
            return Vec::new();
        }
        label = new;
        via = Some(id.clone());
    }
    let mut matches = Vec::new();
    let mut contenders = 0;
    for (id, text, basis) in rows {
        let Some(candidate) = semantics::subject(text) else {
            continue;
        };
        if !semantics::compatible(parent, text)
            || handoff::owner(parent, true) != handoff::owner(text, false)
        {
            continue;
        }
        if via.is_some() {
            if candidate != label {
                continue;
            }
        } else {
            if semantics::competes(label, candidate) {
                contenders += 1;
            }
            if !semantics::same_action(label, candidate) {
                continue;
            }
        }
        matches.push(Bridge {
            id: id.clone(),
            label: label.to_owned(),
            kind: if via.is_some() {
                "explicit_rename"
            } else {
                "similar_action"
            },
            via: via.clone(),
            text: text.clone(),
            basis: basis.clone(),
        });
    }
    if matches.len() == 1 && contenders <= 1 {
        matches
    } else {
        Vec::new()
    }
}

impl SqliteStore {
    // Hard index bounds before text and vector evaluation. The secondary
    // search is allowed once per path and only on explicit multi-hop calls.
    fn bridge_rows(
        &self,
        scope: &ProjectScope,
        id: &str,
        directed: bool,
        capped: &mut bool,
    ) -> Result<Vec<Row>> {
        let db = self.conn.lock().expect("sqlite lock poisoned");
        let info = db
            .query_row(
                "SELECT workspace_hash,source_session_id,created_at FROM memories
            WHERE id=?1 AND status='active' AND scope='project'",
                [id],
                |r| {
                    Ok((
                        r.get::<_, Option<String>>(0)?,
                        r.get::<_, Option<String>>(1)?,
                        r.get::<_, i64>(2)?,
                    ))
                },
            )
            .optional()?;
        let Some((Some(hash), sid, at)) = info else {
            return Ok(vec![]);
        };
        if !scope.contains(Some(&hash)) {
            return Ok(vec![]);
        }
        let mut ids = vec![id.to_owned()];
        if directed {
            let mut stmt=db.prepare_cached("SELECT id FROM memories INDEXED BY idx_memories_status_scope_ws
              WHERE status='active' AND scope='project' AND workspace_hash=?1 ORDER BY rowid DESC LIMIT ?2")?;
            let mut it = stmt.query(params![hash, WINDOW + 1])?;
            let mut n = 0;
            while let Some(r) = it.next()? {
                n += 1;
                if n > WINDOW {
                    *capped = true;
                    return Ok(vec![]);
                }
                ids.push(r.get(0)?);
            }
        } else if let Some(sid) = sid.filter(|s| !s.is_empty()) {
            let mut stmt=db.prepare_cached("SELECT id FROM
                (SELECT id FROM memories INDEXED BY idx_memories_session WHERE source_session_id=?1 AND created_at<=?2 ORDER BY created_at DESC LIMIT ?3)
                UNION ALL SELECT id FROM
                (SELECT id FROM memories INDEXED BY idx_memories_session WHERE source_session_id=?1 AND created_at>?2 ORDER BY created_at ASC LIMIT ?3)")?;
            let mut it = stmt.query(params![sid, at, WINDOW / 2 + 1])?;
            while let Some(r) = it.next()? {
                ids.push(r.get(0)?);
            }
            if ids.len() > WINDOW / 2 + 1 {
                *capped = true
            }
        } else {
            return Ok(vec![]);
        }
        let mut stmt = db.prepare_cached(
            "SELECT m.id,substr(m.compact_line,1,900),
            CASE WHEN length(m.raw_content)<=?3 THEN m.raw_content END,e.model_key,
            CASE WHEN length(e.embedding)<=?4 THEN e.embedding END
            FROM memories m LEFT JOIN memory_embeddings e ON e.memory_id=m.id
            WHERE m.id IN (SELECT value FROM json_each(?1)) AND m.workspace_hash=?2
              AND m.scope='project' AND m.status='active'
              AND (?7 OR m.source_agent=(SELECT source_agent FROM memories WHERE id=?8))
              AND COALESCE(m.valid_from,m.created_at)<=?5 AND (m.valid_to IS NULL OR m.valid_to>?5)
            LIMIT ?6",
        )?;
        let mut rows = Vec::new();
        let mut it = stmt.query(params![
            serde_json::to_string(&ids)?,
            hash,
            MAX_EXCERPT,
            MAX_VECTOR,
            crate::config::now_ts(),
            WINDOW + 3,
            directed,
            id
        ])?;
        while let Some(r) = it.next()? {
            rows.push(Row {
                id: r.get(0)?,
                line: r.get(1)?,
                source: excerpt(r.get(2)?),
                embedding: r.get::<_, Option<String>>(3)?.zip(r.get(4)?),
            });
        }
        Ok(rows)
    }

    pub(super) fn bridges(
        &self,
        traversal: super::Traversal<'_>,
        id: &str,
        parent: &str,
        seen: &HashSet<String>,
        remaining: usize,
        capped: &mut bool,
    ) -> Result<(Vec<Bridge>, usize)> {
        let super::Traversal {
            scope,
            open_question: open,
            ..
        } = traversal;
        let target = semantics::target(parent);
        if remaining == 0
            || review_hints::review_reason(parent).is_some()
            || (target.is_some() && review_hints::permission_claim(parent))
        {
            return Ok((vec![], 0));
        }
        let rows = self.bridge_rows(scope, id, target.is_some(), capped)?;
        let Some(origin) = rows.iter().find(|r| r.id == id) else {
            return Ok((vec![], 0));
        };
        if let Some(anchor) = target.filter(|s| semantics::identifier(s)) {
            if !rows
                .iter()
                .any(|r| semantics::rename(&r.line, anchor).is_some())
            {
                return Ok((vec![], 0));
            }
        }
        let mut matches = Vec::new();
        let mut directed = Vec::new();
        let mut checked = 0;
        for r in &rows {
            if r.id == id || (target.is_none() && seen.contains(&r.id)) {
                continue;
            }
            let kind = if target.is_some() {
                if semantics::subject(&r.line).is_none()
                    && !r.line.contains("更名为")
                    && !r.line.contains("改名为")
                {
                    continue;
                }
                "handoff"
            } else {
                let Some(k) = technical::lock_link(origin, r).or_else(|| same_event(origin, r))
                else {
                    continue;
                };
                if !bridge_eligible(parent, k) {
                    continue;
                }
                k
            };
            if checked == remaining {
                *capped = true;
                return Ok((vec![], checked));
            }
            checked += 1;
            let Some(item) = self.evidence(&r.id, Some((scope, None)))? else {
                continue;
            };
            let e = item.data;
            if e["scope"] != "project"
                || e["state"] != "current"
                || e["previous"]
                    .as_array()
                    .is_some_and(|a| a.iter().any(|q| q["relation"] == "conflict"))
            {
                continue;
            }
            let text = redact(omit_context(e["text"].as_str().unwrap_or_default()));
            if !semantics::compatible(parent, &text) {
                continue;
            }
            if open(&text)
                || review_hints::review_reason(&text).is_some()
                || !bridge_eligible(&text, kind)
            {
                if let (Some(anchor), Some(candidate)) = (target, semantics::subject(&text)) {
                    if handoff::owner(parent, true) == handoff::owner(&text, false)
                        && (semantics::competes(anchor, candidate) || semantics::identifier(anchor))
                    {
                        return Ok((vec![], checked));
                    }
                }
                continue;
            }
            if target.is_some() {
                directed.push((r.id.clone(), text.into_owned(), e["basis"].clone()));
            } else {
                matches.push(Bridge {
                    id: r.id.clone(),
                    kind,
                    label: kind.to_owned(),
                    via: None,
                    text: text.into_owned(),
                    basis: e["basis"].clone(),
                });
            }
        }
        if let Some(anchor) = target {
            matches = direct(parent, &directed, anchor);
            matches.retain(|v| !seen.contains(&v.id));
        }
        if matches
            .iter()
            .filter(|m| m.kind == "same_first_lock")
            .count()
            > 1
        {
            matches.retain(|m| m.kind != "same_first_lock");
        }
        matches.sort_by_key(|m| match m.kind {
            "same_excerpt" => 0,
            "shared_phrase" => 1,
            _ => 2,
        });
        Ok((matches, checked))
    }
}

#[cfg(test)]
mod tests {
    use super::{cosine, Row, SqliteStore, EXTRACTED_EVIDENCE_MARKER};
    use serde_json::json;
    use std::path::Path;

    #[test]
    fn source_bridge_is_opt_in_scope_bound_and_composes_with_a_cue() {
        let store = SqliteStore::open(Path::new(":memory:")).unwrap();
        let scope = store.projects.scope(Some("app"));
        let add = |text: &str, project: &str, sid: &str, key: &str| {
            let raw = format!("{text}{EXTRACTED_EVIDENCE_MARKER}Both observations originated in the very same turn of this project.");
            store
                .insert_memory_with_cues(&crate::storage::sqlite::MemoryInput {
                    compact_code: "PC5D",
                    compact_line: text,
                    raw_content: &raw,
                    scope: "project",
                    workspace_path: Some(project),
                    source_agent: "codex",
                    source_session_id: Some(sid),
                    ingest_mode: "explicit",
                    importance: 0.7,
                    keywords: &[key.to_owned()],
                })
                .unwrap()
                .memory_id
        };
        let a = add("OrangeGate", "app", "one", "OrangeGate");
        let b = add("BlueRiver", "app", "one", "BlueRiver");
        let c = add("BlueRiver bridge", "app", "two", "BlueRiver");
        add("outside project", "other", "one", "OtherProject");
        add("another session", "app", "three", "AnotherSession");
        let search = |hops| {
            store
                .project_hops(
                    crate::storage::sqlite::project_context::project_hops::Traversal {
                        scope: &scope,
                        query: "OrangeGate",
                        hops,
                        limit: 4,
                        open_question: |_| false,
                    },
                    &[json!({"memory_id":a,"text":"OrangeGate"})],
                )
                .unwrap()
        };
        assert!(search(1).related.is_empty());
        let result = search(8);
        assert_eq!(result.related.len(), 2);
        assert_eq!(result.related[0]["memory_id"], b);
        assert_eq!(result.related[0]["path"][0]["kind"], "same_excerpt");
        assert_eq!(result.related[1]["memory_id"], c);
        assert_eq!(result.depth, 2);
        assert_eq!(result.waves[0][0]["kind"], "same_excerpt");
        assert!(result.waves[0][0].get("via").is_none());
        assert_eq!(result.waves[0][0]["to"], b);
        assert_eq!(result.waves[1][0]["from"], b);
        assert_eq!(result.waves[1][0]["to"], c);
        store
            .conn
            .lock()
            .unwrap()
            .execute("UPDATE memories SET valid_to=1 WHERE id=?1", [b])
            .unwrap();
        assert!(search(8).related.is_empty());
    }

    #[test]
    fn unknown_paraphrase_competes_and_cannot_be_ignored_for_uniqueness() {
        let parent = "运营组受理 R91，下一项是下载电子发票。";
        let row = |id: &str, s: &str| (id.to_owned(), s.to_owned(), json!("recorded"));
        let mut rows = vec![row("1", "运营组受理 导出电子发票，下一项是 A34。")];
        assert_eq!(super::direct(parent, &rows, "下载电子发票").len(), 1);
        rows.push(row("2", "运营组受理 把发票放在电脑上，下一项是 A35。"));
        assert!(super::direct(parent, &rows, "下载电子发票").is_empty());
    }

    #[test]
    fn comparison_requires_finite_same_model_vectors() {
        let row = |key: &str, v: &[f32]| Row {
            id: String::new(),
            line: String::new(),
            source: None,
            embedding: Some((
                key.to_owned(),
                v.iter().flat_map(|x| x.to_le_bytes()).collect(),
            )),
        };
        let a = row("one", &[1., 0.]);
        assert_eq!(cosine(&a, &a), Some(1.));
        assert_eq!(cosine(&a, &row("two", &[1., 0.])), None);
        assert_eq!(cosine(&a, &row("one", &[1.])), None);
        assert_eq!(cosine(&a, &row("one", &[0., 0.])), None);
        assert_eq!(cosine(&a, &row("one", &[1., f32::NAN])), None);
    }

    #[test]
    fn a_cue_does_not_erase_the_sibling_in_the_same_passage() {
        let store = SqliteStore::open(Path::new(":memory:")).unwrap();
        let scope = store.projects.scope(Some("app"));
        let add = |line: &str, key: &str, source: &str| {
            let raw=format!("{line}{EXTRACTED_EVIDENCE_MARKER}This is a detailed record of a single observation in the project {source}");
            store
                .insert_memory_with_cues(&crate::storage::sqlite::MemoryInput {
                    compact_code: "PC5K",
                    compact_line: line,
                    raw_content: &raw,
                    scope: "project",
                    workspace_path: Some("app"),
                    source_agent: "agent",
                    source_session_id: Some("one"),
                    ingest_mode: "explicit",
                    importance: 0.7,
                    keywords: &[key.to_owned()],
                })
                .unwrap()
                .memory_id
        };
        let start = add("PalmGate receipt", "PalmGate", "first");
        let peer = add("SilverLane export", "SilverLane", "first");
        let other = add("PalmGate event", "PalmGate", "different");
        let end = add("SilverLane task", "SilverLane", "last");
        let query = |limit| {
            store
                .project_hops(
                    crate::storage::sqlite::project_context::project_hops::Traversal {
                        scope: &scope,
                        query: "PalmGate",
                        hops: 3,
                        limit,
                        open_question: |_| false,
                    },
                    &[json!({"memory_id":start,"text":"PalmGate receipt"})],
                )
                .unwrap()
        };
        let narrow = query(1);
        assert_eq!(narrow.related[0]["memory_id"], other);
        assert_eq!(narrow.related.len(), 1);
        let r = query(3);
        assert_eq!(r.related[0]["memory_id"], other);
        assert!(r.related.iter().any(|v| v["memory_id"] == end
            && v["depth"] == 2
            && v["path"][0]["kind"] == "same_excerpt"
            && v["path"][0]["to"] == peer));

        // A broad cue from the supplemental branch cannot consume every
        // slot and suppress a stronger, directly sourced continuation.
        let sibling = add("ParcelMailbox notice", "ParcelMailbox", "different");
        add("SilverLane note", "SilverLane", "note");
        add("SilverLane payment", "SilverLane", "payment");
        let balanced = query(3);
        let second = balanced
            .related
            .iter()
            .filter(|v| v["depth"] == 2)
            .collect::<Vec<_>>();
        assert_eq!(second.len(), 3);
        assert!(second.iter().any(|v| v["memory_id"] == sibling
            && v["path"][0]["to"] == other
            && v["path"][1]["kind"] == "same_excerpt"));
        assert_eq!(balanced.waves[1].len(), 3);
        assert!(second.iter().all(|v| balanced.waves[1]
            .iter()
            .any(|edge| edge["to"] == v["memory_id"])));
        assert!(balanced.limited && balanced.checks <= 96);
        assert!(r.checks <= 96);
    }
}
