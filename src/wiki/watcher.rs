use crate::config::AppConfig;
use crate::engine::graph::NeuronGraph;
use crate::storage::sqlite::SqliteStore;
use crate::wiki::parser::{parse_wiki_markdown, project_wiki_workspace};
use anyhow::Result;
use notify::{Event, RecursiveMode, Watcher};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use tracing::{info, warn};

pub fn sync_wiki_directory(
    cfg: &AppConfig,
    store: &SqliteStore,
    graph: &Arc<RwLock<NeuronGraph>>,
) -> Result<usize> {
    let _lock = super::editor::lock_writes();
    let root = cfg.resolved_wiki_dir();
    if !root.exists() {
        fs::create_dir_all(&root)?;
        return Ok(0);
    }
    let mut md_files = Vec::new();
    collect_md_files(&root, &mut md_files);

    let mut updated = 0;
    for path in md_files {
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if name == "index.md" || name == "log.md" {
            continue;
        }
        if let Ok(raw) = fs::read_to_string(&path) {
            let parsed = parse_wiki_markdown(&root, &path, &raw);
            let (_, changed, _) = store.upsert_wiki_page(
                &parsed.slug,
                &parsed.rel_path,
                &parsed.title,
                &parsed.compact_summary,
                &parsed.scope,
                project_wiki_workspace(&parsed.slug).as_deref(),
                &parsed.headings,
                &parsed.content_sha256,
                &parsed.tags,
                &parsed.wikilinks,
            )?;
            if changed {
                updated += 1;
            }
        }
    }

    if updated > 0 {
        let snap = store.load_graph_snapshot(&cfg.embedding.index())?;
        *graph.write().expect("graph write lock poisoned") = NeuronGraph::from_snapshot(snap);
        rebuild_index_md(&root, store)?;
    }
    Ok(updated)
}

pub fn rebuild_index_md(wiki_root: &Path, store: &SqliteStore) -> Result<()> {
    let pages = store.list_wiki_pages()?;
    let mut lines = vec![
        "# Local LLM Wiki Index".to_string(),
        String::new(),
        "> Auto-maintained by `amem daemon`. Human-editable Markdown neocortex.".to_string(),
        String::new(),
    ];
    for p in pages {
        lines.push(format!(
            "- **[[{}|{}]]** — {}",
            p.slug, p.title, p.compact_summary
        ));
    }
    fs::write(wiki_root.join("index.md"), lines.join("\n") + "\n")?;
    Ok(())
}

fn collect_md_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() && !p.ends_with(".amem-trash") && !p.ends_with(".git") {
            collect_md_files(&p, out);
        } else if p.extension().and_then(|e| e.to_str()) == Some("md") {
            out.push(p);
        }
    }
}

pub fn spawn_wiki_watcher(
    cfg: AppConfig,
    store: SqliteStore,
    graph: Arc<RwLock<NeuronGraph>>,
) {
    if !cfg.wiki.watch_fs {
        return;
    }
    let root = cfg.resolved_wiki_dir();
    let _ = fs::create_dir_all(&root);

    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<Event>();
    tokio::spawn(async move {
        let watcher_res = notify::recommended_watcher(move |res: notify::Result<Event>| {
            if let Ok(ev) = res {
                let _ = tx.send(ev);
            }
        });
        let mut watcher = match watcher_res {
            Ok(w) => w,
            Err(e) => {
                warn!("wiki watcher init failed: {}", e);
                return;
            }
        };
        if let Err(e) = watcher.watch(&root, RecursiveMode::Recursive) {
            warn!("wiki watcher failed to watch {:?}: {}", root, e);
            return;
        }
        info!("wiki watcher active on {:?}", root);

        while let Some(ev) = rx.recv().await {
            let is_md = ev
                .paths
                .iter()
                .any(|p| p.extension().and_then(|e| e.to_str()) == Some("md"));
            if is_md {
                if let Ok(n) = sync_wiki_directory(&cfg, &store, &graph) {
                    if n > 0 {
                        info!("wiki watcher synced {} changed pages", n);
                    }
                }
            }
        }
    });
}
