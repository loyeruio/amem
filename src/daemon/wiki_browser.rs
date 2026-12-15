use super::server::AppState;
use crate::config::sha256_hex;
use crate::quality::omit_context;
use crate::storage::sqlite::{WikiConversation, WikiListing};
use crate::wiki::parser::{project_wiki_workspace, session_wiki_slug};
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::Json;
use regex::{Captures, Regex};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::sync::LazyLock;

type BrowseError = (StatusCode, String);

#[derive(Deserialize)]
pub(super) struct LibraryQuery {
    slug: Option<String>,
    session_id: Option<String>,
}

#[derive(Serialize)]
pub(super) struct Library {
    project: Option<String>,
    pages: Vec<PageTitle>,
}

#[derive(Serialize)]
struct PageTitle {
    slug: String,
    title: String,
}

impl From<WikiListing> for PageTitle {
    fn from(page: WikiListing) -> Self {
        Self {
            slug: page.slug,
            title: page.title,
        }
    }
}

#[derive(PartialEq, Eq)]
enum Owner<'a> {
    Workspace(String),
    History(&'a str),
    Project(String),
    Session(String),
    Shared,
}

fn normalized_workspace(path: &str) -> String {
    let normalized = path.replace('\\', "/");
    if normalized.as_bytes().get(1) == Some(&b':') {
        normalized.to_lowercase()
    } else {
        normalized
    }
}

fn history_digest(session: &WikiConversation) -> String {
    let key = match session
        .workspace_path
        .as_deref()
        .filter(|path| !path.is_empty())
    {
        Some(path) => path.replace('\\', "/").to_lowercase(),
        None => format!("agent:{}", session.agent),
    };
    sha256_hex(&key)[..14].to_owned()
}

fn history_key(slug: &str) -> Option<&str> {
    let (key, page) = slug.strip_prefix("history/")?.split_once('-')?;
    (key.len() == 14
        && key.bytes().all(|byte| byte.is_ascii_hexdigit())
        && !page.is_empty()
        && page.bytes().all(|byte| byte.is_ascii_digit()))
    .then_some(key)
}

fn workspace_label(path: &str) -> Option<&str> {
    path.rsplit(['/', '\\']).find(|part| !part.is_empty())
}

struct Owners<'a> {
    history: HashMap<String, &'a str>,
    workspace: HashMap<&'a str, &'a str>,
    session: HashMap<String, &'a str>,
}

impl<'a> Owners<'a> {
    fn new(conversations: &'a [WikiConversation]) -> Self {
        let mut owners = Self {
            history: HashMap::new(),
            workspace: HashMap::new(),
            session: HashMap::new(),
        };
        for session in conversations {
            if let Some(path) = session
                .workspace_path
                .as_deref()
                .filter(|path| !path.is_empty())
            {
                owners
                    .history
                    .entry(history_digest(session))
                    .or_insert(path);
                if let Some(hash) = session.workspace_hash.as_deref() {
                    owners.workspace.entry(hash).or_insert(path);
                }
                owners.session.insert(sha256_hex(&session.session_id), path);
            }
        }
        owners
    }

    fn find<'p>(&self, page: &'p WikiListing) -> (Owner<'p>, Option<String>) {
        let workspace = |path: &str| {
            (
                Owner::Workspace(normalized_workspace(path)),
                workspace_label(path).map(str::to_owned),
            )
        };
        if let Some(key) = history_key(&page.slug) {
            return self
                .history
                .get(key)
                .map(|path| workspace(path))
                .unwrap_or_else(|| {
                    let project = page
                        .title
                        .split_once(" · ")
                        .map(|(label, _)| label.to_owned());
                    (Owner::History(key), project)
                });
        }
        let identity = project_wiki_workspace(&page.slug);
        if let Some(hash) = page.workspace_hash.as_deref().or(identity.as_deref()) {
            if let Some(digest) = hash.strip_prefix("session:") {
                return self
                    .session
                    .get(digest)
                    .map(|path| workspace(path))
                    .unwrap_or_else(|| (Owner::Session(digest.to_owned()), None));
            }
            return self
                .workspace
                .get(hash)
                .map(|path| workspace(path))
                .unwrap_or_else(|| (Owner::Project(hash.to_owned()), None));
        }
        if let Some((directory, _)) = page
            .slug
            .rsplit_once('/')
            .filter(|_| page.slug.starts_with("projects/"))
        {
            return (Owner::Project(directory.to_owned()), None);
        }
        (Owner::Shared, None)
    }
}

pub(super) async fn library(
    State(state): State<AppState>,
    Query(query): Query<LibraryQuery>,
) -> Result<Json<Library>, BrowseError> {
    tokio::task::spawn_blocking(move || load_library(state, query))
        .await
        .map_err(failure)?
        .map(Json)
}

fn load_library(state: AppState, query: LibraryQuery) -> Result<Library, BrowseError> {
    match (query.slug, query.session_id) {
        (Some(slug), None) => {
            let pages = state.store.wiki_listings().map_err(failure)?;
            let anchor = pages
                .iter()
                .find(|page| page.slug == slug)
                .ok_or_else(missing)?;
            let conversations = state.store.wiki_conversations().map_err(failure)?;
            let owners = Owners::new(&conversations);
            let (owner, project) = owners.find(anchor);
            let pages = pages
                .iter()
                .filter(|page| owners.find(page).0 == owner)
                .map(|page| PageTitle {
                    slug: page.slug.clone(),
                    title: page.title.clone(),
                })
                .collect();
            Ok(Library { project, pages })
        }
        (None, Some(id)) => {
            let conversations = state.store.wiki_conversations().map_err(failure)?;
            let session = conversations
                .iter()
                .find(|entry| entry.session_id == id)
                .ok_or_else(missing)?;
            let pages = state.store.wiki_listings().map_err(failure)?;
            let direct = state.store.wiki_links_from_session(&id).map_err(failure)?;
            let session_slug = session_wiki_slug(&id);
            let history_key_for_session = history_digest(session);
            let directory = state.cfg.resolved_wiki_dir();
            let pages = pages
                .into_iter()
                .filter(|page| {
                    page.slug == session_slug
                        || direct.contains(&page.slug)
                        || (history_key(&page.slug) == Some(history_key_for_session.as_str())
                            && fs::read_to_string(directory.join(&page.rel_path)).is_ok_and(
                                |raw| {
                                    legacy_sources(&raw)
                                        .any(|(_, source)| source.session == Some(id.as_str()))
                                },
                            ))
                })
                .map(PageTitle::from)
                .collect();
            let project = session
                .workspace_path
                .as_deref()
                .and_then(workspace_label)
                .map(str::to_owned);
            Ok(Library { project, pages })
        }
        _ => Err((
            StatusCode::BAD_REQUEST,
            "Provide a Wiki slug or a conversation ID".into(),
        )),
    }
}

#[derive(Deserialize)]
pub(super) struct DocumentQuery {
    slug: String,
    version: Option<i64>,
}

#[derive(Serialize)]
pub(super) struct Document {
    #[serde(skip_serializing_if = "Option::is_none")]
    review: Option<serde_json::Value>,
    wiki_id: String,
    revision: String,
    history: crate::storage::sqlite::evidence::Journal,
    title: String,
    project: Option<String>,
    preview: String,
    content: String,
    sources: Vec<Source>,
}

#[derive(Serialize)]
struct Source {
    memory_id: Option<String>,
    number: usize,
    session_id: String,
    title: String,
    agent: String,
    turn_index: Option<usize>,
}

#[derive(Clone, Copy)]
struct Citation<'a> {
    memory: &'a str,
    session: Option<&'a str>,
}

static LEGACY_ROW: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^- \[(\d+)\] \S+ · `([^`\r\n]+)` · `([A-Za-z0-9_-]+)`[ \t\r]*$").unwrap()
});
static SOURCE_COMMENT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"<!--\s*src:\s*([A-Za-z0-9_-]+(?:\s*[,，\s]\s*[A-Za-z0-9_-]+)*)\s*-->").unwrap()
});
// Protect inline code and complete links while converting generated citation numbers.
static INLINE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"`[^`]*`|\[[^\]]*\]\([^)]*\)|\[(\d+)\]").unwrap());

fn legacy_sources(raw: &str) -> impl Iterator<Item = (usize, Citation<'_>)> {
    let footer = raw
        .rsplit_once("\n## 会话来源")
        .map_or("", |(_, tail)| tail);
    LEGACY_ROW.captures_iter(footer).filter_map(|row| {
        Some((
            row.get(1)?.as_str().parse().ok()?,
            Citation {
                session: Some(row.get(2)?.as_str()),
                memory: row.get(3)?.as_str(),
            },
        ))
    })
}

fn split_document(raw: &str) -> (&str, BTreeMap<usize, Citation<'_>>) {
    let body = raw.trim_start_matches('\u{feff}');
    let body = body
        .strip_prefix("---\n")
        .and_then(|rest| rest.split_once("\n---\n"))
        .map_or(body, |(_, content)| content);
    let legacy: BTreeMap<_, _> = legacy_sources(body).collect();
    if legacy.is_empty() {
        (body, legacy)
    } else {
        (
            body.rsplit_once("\n## 会话来源")
                .map_or(body, |(text, _)| text),
            legacy,
        )
    }
}

fn display_body<'a>(
    body: &'a str,
    citations: &mut BTreeMap<usize, Citation<'a>>,
    legacy: bool,
) -> (String, String) {
    let mut numbers: HashMap<_, _> = citations
        .iter()
        .map(|(number, cite)| (cite.memory, *number))
        .collect();
    let mut content = String::new();
    let mut preview = String::new();
    let mut fence: Option<(char, usize)> = None;
    for line in body.lines() {
        let trimmed = line.trim_start();
        if let Some(character) = trimmed.chars().next().filter(|ch| ['`', '~'].contains(ch)) {
            let width = trimmed.chars().take_while(|ch| *ch == character).count();
            if width >= 3 {
                match fence {
                    None => fence = Some((character, width)),
                    Some((opening, minimum))
                        if opening == character
                            && width >= minimum
                            && trimmed[width..].trim().is_empty() =>
                    {
                        fence = None
                    }
                    _ => {}
                }
                content.push_str(line);
                content.push('\n');
                continue;
            }
        }
        if fence.is_some() {
            content.push_str(line);
            content.push('\n');
            continue;
        }
        let mut last = 0;
        let mut display = String::new();
        let mut inline_numbers = Vec::new();
        let mut appended = Vec::new();
        for marker in SOURCE_COMMENT.captures_iter(line) {
            let span = marker.get(0).expect("complete source marker");
            display.push_str(&line[last..span.start()]);
            last = span.end();
            let ids = marker.get(1).expect("source IDs").as_str();
            for id in ids
                .split(|ch: char| ch.is_whitespace() || ch == ',' || ch == '，')
                .filter(|id| !id.is_empty())
            {
                if let Some(&number) = numbers.get(id) {
                    appended.push(number);
                } else if !legacy {
                    let number = citations
                        .last_key_value()
                        .map_or(1, |(number, _)| number + 1);
                    citations.insert(
                        number,
                        Citation {
                            memory: id,
                            session: None,
                        },
                    );
                    numbers.insert(id, number);
                    appended.push(number);
                }
            }
        }
        display.push_str(&line[last..]);
        if preview.is_empty() && !trimmed.starts_with('#') {
            let clean = INLINE.replace_all(display.trim(), |part: &Captures<'_>| {
                if legacy
                    && part
                        .get(1)
                        .and_then(|n| n.as_str().parse::<usize>().ok())
                        .is_some_and(|n| citations.contains_key(&n))
                {
                    String::new()
                } else {
                    part[0].trim_matches('`').to_owned()
                }
            });
            let clean = clean.trim_start_matches("- ").trim();
            if clean.chars().any(char::is_alphanumeric) {
                preview = clean.chars().take(190).collect();
                if clean.chars().count() > 190 {
                    preview.push('…');
                }
            }
        }
        let rendered = INLINE.replace_all(display.trim_end(), |part: &Captures<'_>| {
            if let Some(number) = part
                .get(1)
                .and_then(|n| n.as_str().parse::<usize>().ok())
                .filter(|n| legacy && citations.contains_key(n))
            {
                inline_numbers.push(number);
                source_link(number)
            } else {
                part[0].to_owned()
            }
        });
        content.push_str(&rendered);
        for number in appended {
            if !inline_numbers.contains(&number) {
                inline_numbers.push(number);
                content.push(' ');
                content.push_str(&source_link(number));
            }
        }
        content.push('\n');
    }
    (content, preview)
}

fn source_link(number: usize) -> String {
    format!("[{number}](#wiki-source-{number})")
}

pub(super) async fn document(
    State(state): State<AppState>,
    Query(query): Query<DocumentQuery>,
) -> Result<Json<Document>, BrowseError> {
    tokio::task::spawn_blocking(move || load_document(state, &query.slug, query.version))
        .await
        .map_err(failure)?
        .map(Json)
}

fn load_document(
    state: AppState,
    slug: &str,
    version: Option<i64>,
) -> Result<Document, BrowseError> {
    let row = state
        .store
        .get_wiki_by_slug(slug)
        .map_err(failure)?
        .ok_or_else(missing)?;
    let raw =
        fs::read_to_string(state.cfg.resolved_wiki_dir().join(&row.rel_path)).map_err(failure)?;
    let mut review = state
        .store
        .topic_review(&row, &raw, version)
        .map_err(failure)?;
    let raw = raw.replace("\r\n", "\n");
    let (body, mut citations) = split_document(&raw);
    let legacy = !citations.is_empty();
    let (content, preview) = display_body(body, &mut citations, legacy);
    if let Some(meta) = review.as_mut() {
        let visible = meta
            .as_object_mut()
            .and_then(|m| m.remove("visible_ids"))
            .unwrap_or_default();
        citations.retain(|_, c| {
            visible
                .as_array()
                .is_some_and(|ids| ids.iter().any(|id| id == c.memory))
        });
        // For a project topic, the visible memory owns the session. A legacy
        // footer cannot redirect it to an arbitrary conversation.
        for citation in citations.values_mut() {
            citation.session = None;
        }
    }
    let topics = row
        .headings
        .iter()
        .filter(|heading| heading.as_str() != "会话来源")
        .take(3)
        .map(String::as_str)
        .collect::<Vec<_>>();
    let preview = if topics.len() >= 2 {
        topics.join(" · ")
    } else {
        preview
    };
    let conversations = state.store.wiki_conversations().map_err(failure)?;
    let owners = Owners::new(&conversations);
    let page = WikiListing {
        workspace_hash: row.workspace_hash,
        slug: row.slug,
        title: row.title,
        rel_path: row.rel_path,
    };
    let (_, project) = owners.find(&page);
    let sessions: HashMap<_, _> = conversations
        .iter()
        .map(|session| (session.session_id.as_str(), session))
        .collect();
    let memories = state
        .store
        .wiki_memory_sources(citations.values().map(|cite| cite.memory))
        .map_err(failure)?;
    let sources = citations
        .into_iter()
        .filter_map(|(number, citation)| {
            let memory = memories.get(citation.memory);
            let session_id = citation
                .session
                .or_else(|| memory.map(|(id, _)| id.as_str()))?;
            let session = sessions.get(session_id)?;
            let turn_index = memory
                .filter(|(id, _)| id == session_id)
                .and_then(|(_, turn)| *turn);
            Some(Source {
                memory_id: memory
                    .filter(|(id, _)| id == session_id)
                    .map(|_| citation.memory.to_owned()),
                number,
                session_id: session_id.to_owned(),
                turn_index,
                title: omit_context(session.title.trim()).to_owned(),
                agent: session.agent.clone(),
            })
        })
        .collect();
    Ok(Document {
        review,
        history: state
            .store
            .wiki_history(&row.id, &row.content_sha256)
            .map_err(failure)?,
        wiki_id: row.id,
        revision: row.content_sha256,
        title: page.title,
        project,
        preview,
        content,
        sources,
    })
}

fn missing() -> BrowseError {
    (
        StatusCode::NOT_FOUND,
        "Wiki or conversation not found".into(),
    )
}

fn failure(error: impl std::fmt::Display) -> BrowseError {
    tracing::warn!(%error, "could not read the Wiki library");
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        "Could not read the Wiki library".into(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wiki_owner_uses_workspace_identity_even_when_project_names_match() {
        let conversations =
            ["C:/first/audit-system", "D:/second/audit-system"].map(|path| WikiConversation {
                session_id: path.to_owned(),
                workspace_path: Some(path.to_owned()),
                workspace_hash: None,
                agent: "codex".into(),
                title: String::new(),
            });
        let make_page = |slug| WikiListing {
            slug,
            title: "audit-system · 会话知识 39".into(),
            rel_path: String::new(),
            workspace_hash: None,
        };
        let first = make_page(format!("history/{}-039", history_digest(&conversations[0])));
        let second = make_page(format!("history/{}-039", history_digest(&conversations[1])));
        let session_page = make_page(session_wiki_slug(&conversations[0].session_id));
        let owners = Owners::new(&conversations);
        assert!(owners.find(&first).0 == owners.find(&session_page).0);
        assert!(owners.find(&first).0 != owners.find(&second).0);
        assert_eq!(owners.find(&first).1.as_deref(), Some("audit-system"));
    }

    #[test]
    fn legacy_document_uses_numbered_sources_and_hides_metadata() {
        let raw = "---\ntitle: Test\namem_history_digest: hash\n---\n\n## Details\n\nLearned [1][2]. <!-- src: old-1 -->\n\n```txt\n[1]\n```\n\n## 会话来源\n\n- [1] workbuddy · `wb:a` · `old-1`\n- [2] codex · `codex:b` · `old-2`\n";
        let (body, mut sources) = split_document(raw);
        let (content, preview) = display_body(body, &mut sources, true);
        assert_eq!(sources[&1].session, Some("wb:a"));
        assert_eq!(sources[&2].session, Some("codex:b"));
        assert_eq!(preview, "Learned .");
        assert_eq!(content.matches("#wiki-source-1").count(), 1);
        assert!(content.contains("[1](#wiki-source-1)[2](#wiki-source-2)"));
        assert!(content.contains("```txt\n[1]\n```"));
        assert!(!content.contains("amem_history_digest") && !content.contains("old-1"));
    }

    #[test]
    fn new_document_numbers_citations_without_touching_ordinary_links() {
        let (body, mut sources) = split_document("See [1](https://example.com). <!-- src: real-a, real-b -->\nRepeat <!-- src: real-a -->");
        let (content, _) = display_body(body, &mut sources, false);
        assert_eq!(sources[&1].memory, "real-a");
        assert_eq!(sources[&2].memory, "real-b");
        assert!(content.contains("[1](https://example.com)"));
        assert_eq!(content.matches("#wiki-source-1").count(), 2);
    }
}
