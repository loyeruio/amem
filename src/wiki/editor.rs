use super::{
    distiller::wiki_citations,
    parser::{parse_wiki_markdown, session_wiki_slug},
    versioning::WikiRepository,
    watcher::rebuild_index_md,
};
use crate::config::sha256_hex;
use crate::daemon::server::{reload_graph_async, AppState};
use crate::storage::sqlite::StoredWikiRow;
use axum::extract::{Path as RoutePath, Query, State};
use axum::http::StatusCode;
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::fs;
use std::io::{ErrorKind, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

const TRASH_PREFIX: &str = ".amem-trash/";
static WIKI_WRITES: Mutex<()> = Mutex::new(());

pub(super) fn lock_writes() -> MutexGuard<'static, ()> {
    WIKI_WRITES.lock().expect("Wiki writes lock")
}

fn unavailable(error: impl std::fmt::Display) -> (StatusCode, String) {
    tracing::warn!(%error, "Wiki change failed");
    (StatusCode::INTERNAL_SERVER_ERROR, "Could not apply the Wiki change".into())
}

type Api<T> = Result<T, (StatusCode, String)>;

#[derive(Deserialize)]
pub(crate) struct EditPage {
    content: Option<String>,
    revision: Option<String>,
    #[serde(default)]
    restore: bool,
}

#[derive(Deserialize)]
pub(crate) struct DeletePage {
    revision: String,
}

fn file_path(root: &Path, rel: &str) -> Api<PathBuf> {
    let rel = Path::new(rel);
    if !rel.components().all(|part| matches!(part, Component::Normal(_))) {
        return Err((StatusCode::BAD_REQUEST, "Invalid Wiki path".into()));
    }
    let path = root.join(rel);
    let mut ancestor = path.as_path();
    while !ancestor.exists() {
        ancestor = ancestor.parent().ok_or_else(|| (StatusCode::BAD_REQUEST, "Invalid Wiki path".into()))?;
    }
    if !ancestor.canonicalize().map_err(unavailable)?.starts_with(root) {
        return Err((StatusCode::BAD_REQUEST, "Invalid Wiki path".into()));
    }
    Ok(path)
}

fn current_wiki(state: &AppState, slug: &str, include_trash: bool) -> Api<StoredWikiRow> {
    let slug = slug.trim_start_matches('/').trim_end_matches(".md");
    state.store.wiki_row(slug, include_trash).map_err(unavailable)?
        .ok_or_else(|| (StatusCode::NOT_FOUND, "Wiki page not found".into()))
}

fn check_revision(path: &Path, revision: Option<&str>) -> Api<String> {
    let content = fs::read_to_string(path).map_err(unavailable)?;
    if revision != Some(sha256_hex(&content).as_str()) {
        return Err((StatusCode::CONFLICT, "This page changed. Reopen it and try again.".into()));
    }
    Ok(content)
}

fn write_markdown(path: &Path, markdown: &str) -> std::io::Result<()> {
    let temp = path.with_extension(format!("{}.tmp", ulid::Ulid::new()));
    let result = fs::write(&temp, markdown).and_then(|()| fs::rename(&temp, path));
    if result.is_err() { let _ = fs::remove_file(&temp); }
    result
}

fn edit_page(state: &AppState, slug: &str, input: EditPage) -> Api<Value> {
    let _lock = lock_writes();
    let root = state.cfg.resolved_wiki_dir().canonicalize().map_err(unavailable)?;
    let row = current_wiki(state, slug, input.restore)?;
    let path = file_path(&root, &row.rel_path)?;
    if input.restore {
        let rel = row.rel_path.strip_prefix(TRASH_PREFIX)
            .ok_or_else(|| (StatusCode::CONFLICT, "Wiki page is already in the library".into()))?;
        let destination = file_path(&root, rel)?;
        if destination.exists() {
            return Err((StatusCode::CONFLICT, "A file already occupies the original Wiki path".into()));
        }
        fs::rename(&path, &destination).map_err(unavailable)?;
        if let Err(error) = state.store.move_wiki_index(&row.id, rel, true) {
            let _ = fs::rename(&destination, &path);
            return Err(unavailable(error));
        }
    } else {
        let markdown = input.content.filter(|content| !content.trim().is_empty() && content.len() <= 512 * 1024)
            .ok_or_else(|| (StatusCode::BAD_REQUEST, "Provide Markdown between 1 byte and 512 KiB".into()))?;
        let previous = check_revision(&path, input.revision.as_deref())?;
        let markdown = markdown.replace("\r\n", "\n");
        let repository = WikiRepository::open(&root, state.cfg.wiki.git_versioning).map_err(unavailable)?;
        if let Some(repo) = &repository { repo.snapshot(&path, "amem: before editing Wiki").map_err(unavailable)?; }
        write_markdown(&path, &markdown).map_err(unavailable)?;
        let page = parse_wiki_markdown(&root, &path, &markdown);
        if let Err(error) = state.store.upsert_wiki_page(&page.slug, &page.rel_path, &page.title, &page.compact_summary,
            &page.scope, row.workspace_hash.as_deref(), &page.headings, &page.content_sha256, &page.tags, &page.wikilinks) {
            let _ = write_markdown(&path, &previous);
            return Err(unavailable(error));
        }
        if let Some(repo) = &repository {
            if let Err(error) = repo.snapshot(&path, "amem: edit Wiki") { tracing::warn!(%error, "could not snapshot edited Wiki"); }
        }
    }
    Ok(json!({ "ok": true, "slug": row.slug }))
}

fn trash_page(state: &AppState, slug: &str, revision: &str) -> Api<Value> {
    let _lock = lock_writes();
    let root = state.cfg.resolved_wiki_dir().canonicalize().map_err(unavailable)?;
    let row = current_wiki(state, slug, false)?;
    let path = file_path(&root, &row.rel_path)?;
    check_revision(&path, Some(revision))?;
    let rel = format!("{TRASH_PREFIX}{}", row.rel_path);
    let destination = file_path(&root, &rel)?;
    if destination.exists() {
        return Err((StatusCode::CONFLICT, "A saved copy already exists in the Wiki recycle directory".into()));
    }
    if let Some(parent) = destination.parent() { fs::create_dir_all(parent).map_err(unavailable)?; }
    fs::rename(&path, &destination).map_err(unavailable)?;
    if let Err(error) = state.store.move_wiki_index(&row.id, &rel, false) {
        let _ = fs::rename(&destination, &path);
        return Err(unavailable(error));
    }
    Ok(json!({ "ok": true, "slug": row.slug }))
}

async fn publish(state: &AppState, event: &str, outcome: Value) -> Api<Json<Value>> {
    reload_graph_async(state).await.map_err(unavailable)?;
    if let Err(error) = rebuild_index_md(&state.cfg.resolved_wiki_dir(), &state.store) {
        tracing::warn!(%error, "could not refresh the Wiki contents page");
    }
    state.telemetry.publish(event, outcome.clone());
    Ok(Json(outcome))
}

fn create_page(state: &AppState, session_id: &str, content: &str) -> Api<Value> {
    if content.trim().is_empty() || content.len() > 512 * 1024 {
        return Err((StatusCode::BAD_REQUEST, "Provide Markdown between 1 byte and 512 KiB".into()));
    }
    let markdown = content.replace("\r\n", "\n");
    let citations = wiki_citations(&markdown).collect::<BTreeSet<_>>();
    if citations.len() > 128 {
        return Err((StatusCode::BAD_REQUEST, "Use up to 128 source memories".into()));
    }
    let citations = citations.into_iter().collect::<Vec<_>>();
    let _lock = lock_writes();
    let root = state.cfg.resolved_wiki_dir().canonicalize().map_err(unavailable)?;
    let slug = session_wiki_slug(session_id);
    let rel = format!("{slug}.md");
    let path = file_path(&root, &rel)?;
    let revision = sha256_hex(&markdown);
    let existing = state.store.wiki_row(&slug, true).map_err(unavailable)?;
    let conflict = || (StatusCode::CONFLICT,
        "This conversation already has a Wiki. Inspect it before editing, or restore it if it was deleted.".into());
    if existing.as_ref().is_some_and(|row| row.rel_path != rel) {
        return Err(conflict());
    }

    let created_file = match fs::symlink_metadata(&path) {
        Ok(metadata) => {
            if !metadata.is_file() || metadata.len() > 512 * 1024
                || fs::read_to_string(&path).map_err(unavailable)? != markdown {
                return Err(conflict());
            }
            if let Some(existing) = existing.as_ref().filter(|page| page.content_sha256 == revision) {
                return Ok(json!({"ok": true, "wiki_id": existing.id, "slug": slug, "revision": revision, "created": false}));
            }
            false
        }
        Err(error) if error.kind() == ErrorKind::NotFound => {
            if existing.is_some() { return Err(conflict()); }
            let parent = path.parent().expect("session Wiki path has a parent");
            fs::create_dir_all(parent).map_err(unavailable)?;
            let mut file = fs::OpenOptions::new().write(true).create_new(true).open(&path)
                .map_err(|error| if error.kind() == ErrorKind::AlreadyExists { conflict() } else { unavailable(error) })?;
            if let Err(error) = file.write_all(markdown.as_bytes()).and_then(|()| file.sync_all()) {
                drop(file);
                let _ = fs::remove_file(&path);
                return Err(unavailable(error));
            }
            true
        }
        Err(error) => return Err(unavailable(error)),
    };
    let page = parse_wiki_markdown(&root, &path, &markdown);
    let wiki_id = match state.store.register_session_wiki(session_id, &page, &citations) {
        Ok(Some(id)) => id,
        outcome => {
            if created_file && fs::read_to_string(&path).is_ok_and(|current| current == markdown) {
                let _ = fs::remove_file(&path);
            }
            return Err(match outcome {
                Ok(_) => (StatusCode::BAD_REQUEST, "Each Wiki citation must refer to a saved memory from this conversation".into()),
                Err(error) => unavailable(error),
            });
        }
    };
    if created_file {
        let snapshot = WikiRepository::open(&root, state.cfg.wiki.git_versioning).and_then(|repo| {
            if let Some(repo) = repo { repo.snapshot(&path, "amem: create conversation Wiki")?; }
            Ok(())
        });
        if let Err(error) = snapshot { tracing::warn!(%error, "could not snapshot new Wiki"); }
    }
    Ok(json!({"ok": true, "wiki_id": wiki_id, "slug": slug, "revision": revision, "created": existing.is_none()}))
}

pub(crate) async fn create_session_wiki(state: &AppState, session_id: String, content: String) -> Api<Json<Value>> {
    let app = state.clone();
    let outcome = tokio::task::spawn_blocking(move || create_page(&app, &session_id, &content))
        .await.map_err(unavailable)??;
    publish(state, "wiki_updated", outcome).await
}

pub(crate) async fn update(State(state): State<AppState>, RoutePath(slug): RoutePath<String>, Json(input): Json<EditPage>) -> Api<Json<Value>> {
    let app = state.clone();
    let outcome = tokio::task::spawn_blocking(move || edit_page(&app, &slug, input)).await.map_err(unavailable)??;
    publish(&state, "wiki_updated", outcome).await
}

pub(crate) async fn delete(State(state): State<AppState>, RoutePath(slug): RoutePath<String>, Query(input): Query<DeletePage>) -> Api<Json<Value>> {
    let app = state.clone();
    let outcome = tokio::task::spawn_blocking(move || trash_page(&app, &slug, &input.revision)).await.map_err(unavailable)??;
    publish(&state, "wiki_deleted", outcome).await
}
