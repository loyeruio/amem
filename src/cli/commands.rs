use crate::config::AppConfig;
use crate::protocol::http_client::DaemonClient;
use crate::protocol::types::*;
use anyhow::Result;

fn current_pwd() -> Option<String> {
    std::env::current_dir()
        .ok()
        .map(|p| p.to_string_lossy().to_string())
}

pub async fn cmd_status(cfg: &AppConfig, json: bool) -> Result<()> {
    let client = DaemonClient::from_config(cfg)?;
    let h = client.health().await?;
    if json {
        println!("{}", serde_json::to_string_pretty(&h)?);
    } else {
        println!(
            "amem daemon: {} | version={} | memories={} | wiki_pages={} | cues={} (pending_embed={}) | synapses={} | active_sessions={}",
            h.status,
            h.version.as_deref().unwrap_or("unknown"),
            h.memories_active,
            h.wiki_pages,
            h.cues_total,
            h.cues_pending_embed,
            h.synapses_total,
            h.sessions_active
        );
        if let Some(pending) = h.collector_pending_windows {
            println!("collector pending extraction windows: {pending}");
        }
        for source in &h.collector_sources {
            let activity = source.last_parse_at.map_or_else(
                || "no parsing activity observed".to_owned(),
                |timestamp| {
                    format!(
                        "last parsing activity {}s ago",
                        crate::config::now_ts().saturating_sub(timestamp).max(0)
                    )
                },
            );
            let initial = if source.parse_ok_count == 0 {
                " · waiting for first successful parse"
            } else {
                ""
            };
            println!("{} · roots {}/{} · observed files {} · parsed {} · failed {} · {activity}{initial}",
                source.adapter, source.available_roots, source.configured_roots, source.observed_files,
                source.parse_ok_count, source.parse_err_count);
        }
        for drift in &h.collector_drifts {
            println!(
                "{} adapter parse drift detected · {} · consecutive failures={} · parsed={} · failed={}",
                drift.adapter, drift.source, drift.consecutive_failures, drift.parse_ok_count, drift.parse_err_count
            );
        }
    }
    Ok(())
}

pub async fn cmd_recall(
    cfg: &AppConfig,
    query: String,
    keywords: Option<String>,
    agent: String,
    session: Option<String>,
    top_k: usize,
    json: bool,
) -> Result<()> {
    let client = DaemonClient::from_config(cfg)?;
    let kw_vec: Vec<String> = keywords
        .map(|s| {
            s.split(',')
                .map(|x| x.trim().to_string())
                .filter(|x| !x.is_empty())
                .collect()
        })
        .unwrap_or_default();

    let resp = client
        .recall(&RecallRequest {
            exclude_memory_ids: Default::default(),
            query,
            keywords: kw_vec,
            workspace_path: current_pwd(),
            source_agent: agent,
            session_id: session,
            top_k,
            wiki_top_k: 3,
            local_only: false,
            include_session_excerpt: false,
            deep_search: false,
        })
        .await?;

    if json {
        println!("{}", serde_json::to_string_pretty(&resp)?);
        return Ok(());
    }

    println!(
        "# amem recall ({}ms{})",
        resp.latency_ms,
        if resp.degraded_mode {
            ", offline-fts"
        } else {
            ""
        }
    );
    if !resp.memory_hits.is_empty() {
        println!("\n## Hippocampus Memories");
        for m in &resp.memory_hits {
            println!(
                "- ({:.2}, id={}) {} [via: {}]",
                m.score,
                m.memory_id,
                m.compact_line,
                m.triggered_by.join(",")
            );
        }
    }
    if !resp.wiki_hits.is_empty() {
        println!("\n## Neocortex Wiki Pointers");
        for w in &resp.wiki_hits {
            println!(
                "- ({:.2}) [[{}]] {} — {} | sections: [{}]",
                w.score,
                w.slug,
                w.title,
                w.compact_summary,
                w.headings.join(", ")
            );
        }
    }
    if !resp.peer_sessions.is_empty() {
        println!("\n## Active Peer Sessions");
        for s in &resp.peer_sessions {
            println!(
                "- {} ({}) mission={} | latest={}",
                s.session_id, s.agent_product, s.mission, s.rolling_digest
            );
        }
    }
    Ok(())
}

#[derive(clap::Args)]
pub(crate) struct RememberArgs {
    content: String,
    #[arg(long)]
    context: Option<String>,
    #[arg(long)]
    gotcha: Option<String>,
    #[arg(short, long)]
    keywords: Option<String>,
    #[arg(long, default_value = "project")]
    scope: String,
    #[arg(long, default_value = "code")]
    domain: String,
    #[arg(long, default_value = "knowledge")]
    mem_type: String,
    #[arg(long, default_value = "cli")]
    agent: String,
    #[arg(long)]
    session: Option<String>,
    #[arg(long, default_value_t = 0.7)]
    importance: f32,
    #[arg(long)]
    json: bool,
}
pub(crate) async fn cmd_remember(cfg: &AppConfig, args: RememberArgs) -> Result<()> {
    let RememberArgs {
        content,
        context,
        gotcha,
        keywords,
        scope,
        domain,
        mem_type,
        agent,
        session,
        importance,
        json,
    } = args;
    let client = DaemonClient::from_config(cfg)?;
    let kw_vec: Vec<String> = keywords
        .map(|s| {
            s.split(',')
                .map(|x| x.trim().to_string())
                .filter(|x| !x.is_empty())
                .collect()
        })
        .unwrap_or_default();

    let resp = client
        .remember(&RememberRequest {
            content,
            preference_topic: None,
            context,
            gotcha,
            keywords: kw_vec,
            scope,
            domain,
            mem_type,
            workspace_path: current_pwd(),
            source_agent: agent,
            source_session_id: session,
            ingest_mode: "explicit".to_string(),
            importance,
        })
        .await?;

    if json {
        println!("{}", serde_json::to_string_pretty(&resp)?);
    } else {
        println!(
            "stored id={} (dedup={}, queued_embed={})\n{}",
            resp.memory_id, resp.deduplicated, resp.queued_embeddings, resp.compact_line
        );
    }
    Ok(())
}

pub async fn cmd_reinforce(
    cfg: &AppConfig,
    target_id: String,
    target_type: String,
    signal: String,
    agent: String,
) -> Result<()> {
    let client = DaemonClient::from_config(cfg)?;
    let resp = client
        .reinforce(&ReinforceRequest {
            target_type,
            target_id,
            signal,
            source_agent: agent,
            session_id: None,
        })
        .await?;
    println!(
        "reinforced ok={} updated_edges={} base_activation={:.3}",
        resp.ok, resp.updated_edges, resp.new_base_activation
    );
    Ok(())
}

pub async fn cmd_session_ls(cfg: &AppConfig, all: bool, json: bool) -> Result<()> {
    let client = DaemonClient::from_config(cfg)?;
    let ws = if all { None } else { current_pwd() };
    let list = client.list_sessions(ws.as_deref()).await?;
    if json {
        println!("{}", serde_json::to_string_pretty(&list)?);
    } else if list.is_empty() {
        println!("no active sessions recorded");
    } else {
        for s in list {
            println!(
                "{} | {} | [{}] | mission={} | latest={}",
                s.session_id, s.agent_product, s.status, s.mission, s.rolling_digest
            );
        }
    }
    Ok(())
}

pub async fn cmd_session_peek(cfg: &AppConfig, session_id: String, json: bool) -> Result<()> {
    let client = DaemonClient::from_config(cfg)?;
    let detail = client.peek_session(&session_id, None).await?;
    if json {
        println!("{}", serde_json::to_string_pretty(&detail)?);
    } else {
        println!(
            "Session: {} ({}, {})\nMission: {}\nDigest:  {}\nRecent Memories:",
            detail.session.session_id,
            detail.session.agent_product,
            detail.session.status,
            detail.session.mission,
            detail.session.rolling_digest
        );
        for m in detail.recent_memories {
            println!("  - {}", m.compact_line);
        }
    }
    Ok(())
}

pub async fn cmd_wiki_ls(cfg: &AppConfig, json: bool) -> Result<()> {
    let client = DaemonClient::from_config(cfg)?;
    let list = client.list_wikis().await?;
    if json {
        println!("{}", serde_json::to_string_pretty(&list)?);
    } else {
        for w in list {
            println!(
                "[[{}]] {} — {} | sections: [{}]",
                w.slug,
                w.title,
                w.compact_summary,
                w.headings.join(", ")
            );
        }
    }
    Ok(())
}

pub async fn cmd_wiki_read(
    cfg: &AppConfig,
    slug: String,
    section: Option<String>,
    json: bool,
) -> Result<()> {
    let client = DaemonClient::from_config(cfg)?;
    let resp = client.read_wiki(&slug, section.as_deref()).await?;
    if json {
        println!("{}", serde_json::to_string_pretty(&resp)?);
    } else {
        println!("{}", resp.content);
    }
    Ok(())
}

pub async fn cmd_consolidate(cfg: &AppConfig, compact: bool, distill: bool) -> Result<()> {
    let client = DaemonClient::from_config(cfg)?;
    let resp = client
        .consolidate(&ConsolidateRequest { compact, distill })
        .await?;
    println!(
        "consolidate done: embedded_cues={} compacted={} distilled_wikis={} pruned_edges={}",
        resp.embedded_cues, resp.compacted_memories, resp.distilled_wikis, resp.pruned_edges
    );
    Ok(())
}

pub async fn cmd_doctor(cfg: &AppConfig, json: bool) -> Result<()> {
    let config_file = crate::config::config_path();
    let db = crate::config::db_path();
    let wiki_dir = cfg.resolved_wiki_dir();
    let wiki_writable = std::fs::create_dir_all(&wiki_dir).is_ok();
    let daemon_health = match DaemonClient::from_config(cfg) {
        Ok(client) => client.health().await.ok(),
        Err(_) => None,
    };
    let hub_binding = crate::hub::edge::binding_summary();

    let mut detected_sources = Vec::new();
    for source in &cfg.collector.sources {
        let p = crate::config::expand_tilde(&source.path);
        detected_sources.push(serde_json::json!({
            "adapter": source.adapter,
            "path": p.display().to_string(),
            "exists": p.exists(),
        }));
    }
    let claude_dir = crate::config::expand_tilde("~/.claude/projects");
    let claude_exists = claude_dir.exists();

    let emb_ok = crate::embedding::openai_compat::EmbeddingClient::new(cfg.embedding.clone())
        .is_configured();
    let rer_ok =
        crate::embedding::reranker::RerankerClient::new(cfg.reranker.clone()).is_configured();
    let llm_ok = crate::embedding::openai_compat::LlmClient::new(cfg.llm.clone()).is_configured();

    let report = serde_json::json!({
        "config_path": config_file.display().to_string(),
        "config_exists": config_file.exists(),
        "db_path": db.display().to_string(),
        "db_exists": db.exists(),
        "wiki_dir": wiki_dir.display().to_string(),
        "wiki_writable": wiki_writable,
        "daemon_reachable": daemon_health.is_some(),
        "daemon": daemon_health,
        "hub_binding": hub_binding.as_ref().map(|(h, m)| serde_json::json!({"hub": h, "machine_id": m})),
        "models": {
            "embedding_configured": emb_ok,
            "reranker_configured": rer_ok,
            "llm_configured": llm_ok,
        },
        "collector_sources": detected_sources,
        "claude_code_dir_exists": claude_exists,
    });

    if json {
        println!("{}", serde_json::to_string_pretty(&report)?);
        return Ok(());
    }

    println!("amem doctor");
    println!(
        "  [{}] Config: {}",
        if config_file.exists() { "OK" } else { "INFO" },
        config_file.display()
    );
    println!(
        "  [{}] Database: {}",
        if db.exists() { "OK" } else { "INFO" },
        db.display()
    );
    println!(
        "  [{}] Wiki vault: {}",
        if wiki_writable { "OK" } else { "WARN" },
        wiki_dir.display()
    );
    match &daemon_health {
        Some(h) => println!(
            "  [OK] Daemon: reachable (memories={}, wiki={}, cues={}, active_sessions={})",
            h.memories_active, h.wiki_pages, h.cues_total, h.sessions_active
        ),
        None => println!(
            "  [WARN] Daemon: not reachable at http://{}:{} (run `amem up`)",
            cfg.daemon.host, cfg.daemon.port
        ),
    }
    match &hub_binding {
        Some((hub, mid)) => println!("  [OK] Hub binding: {} (machine={})", hub, mid),
        None => println!("  [INFO] Hub binding: standalone local mode"),
    }

    println!(
        "  [{}] Models: embedding={} | reranker={} | llm={}",
        if emb_ok && llm_ok { "OK" } else { "INFO" },
        if emb_ok { "ready" } else { "offline-fts" },
        if rer_ok { "ready" } else { "disabled" },
        if llm_ok { "ready" } else { "disabled" }
    );
    let found_adapters: Vec<&str> = cfg
        .collector
        .sources
        .iter()
        .filter(|s| crate::config::expand_tilde(&s.path).exists())
        .map(|s| s.adapter.as_str())
        .collect();
    println!(
        "  [{}] Collector directories: {}{}",
        if found_adapters.is_empty() {
            "INFO"
        } else {
            "OK"
        },
        if found_adapters.is_empty() {
            "none found yet".to_string()
        } else {
            found_adapters.join(", ")
        },
        if claude_exists {
            " (+ ~/.claude/projects detected)"
        } else {
            ""
        }
    );
    Ok(())
}

fn copy_dir_recursive(src: &std::path::Path, dst: &std::path::Path) -> Result<()> {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        let target = dst.join(entry.file_name());
        if ty.is_dir() {
            copy_dir_recursive(&entry.path(), &target)?;
        } else if ty.is_file() {
            std::fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

pub fn cmd_data_migrate(target: &std::path::Path) -> Result<()> {
    let current = crate::config::data_dir();
    let dest = crate::config::expand_tilde(&target.to_string_lossy());
    if current == dest {
        println!("Data directory is already at {}", dest.display());
        return Ok(());
    }
    if std::env::var_os("AMEM_PERSONAL_DATA_DIR").is_some() {
        anyhow::bail!("Clear AMEM_PERSONAL_DATA_DIR before migrating the default personal library");
    }
    anyhow::ensure!(dest.is_absolute(), "Target must be an absolute directory");
    if dest.exists() {
        anyhow::ensure!(
            std::fs::read_dir(&dest)?.next().is_none(),
            "Target directory must be empty"
        );
    }
    std::fs::create_dir_all(&dest)?;
    let dest = dest.canonicalize()?;

    if current.exists() {
        let current = current.canonicalize()?;
        anyhow::ensure!(
            !dest.starts_with(&current) && !current.starts_with(&dest),
            "Source and destination directories cannot overlap"
        );
        for name in [
            "memory.db",
            "memory.db-wal",
            "machine.key",
            "daemon.token",
            "config.yaml",
            "personal-settings.json",
            crate::personal::insights::INSIGHTS_FILE,
            crate::personal::foil::FOIL_FILE,
        ] {
            let src_file = current.join(name);
            if src_file.is_file() {
                std::fs::copy(&src_file, dest.join(name))?;
            }
        }
        for dir in [
            "wiki",
            "collector-queue",
            "collector-live-queue",
            "annotation-checkpoints",
        ] {
            let src_dir = current.join(dir);
            if src_dir.is_dir() {
                copy_dir_recursive(&src_dir, &dest.join(dir))?;
            }
        }
    }

    let pointer = crate::config::data_dir_pointer_path();
    if let Some(parent) = pointer.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let pending = pointer.with_extension(format!("{}.tmp", ulid::Ulid::new()));
    std::fs::write(&pending, format!("{}\n", dest.display()))?;
    if let Err(error) = std::fs::rename(&pending, &pointer) {
        let _ = std::fs::remove_file(pending);
        return Err(error.into());
    }
    println!(
        "Migrated AMEM data from {} -> {}",
        current.display(),
        dest.display()
    );
    println!(
        "The personal library will use the location stored at {}.",
        pointer.display()
    );
    Ok(())
}
