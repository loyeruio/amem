use super::{SqliteStore, TurnAnnotation, TURN_ANNOTATION_PREFIX};
use crate::config::{now_ts, sha256_hex};
use crate::engine::memory_scope::{older_note_is_session_local, EXTRACTED_EVIDENCE_MARKER};
use crate::quality::redact;
use crate::storage::project_identity::ProjectScope;
use anyhow::{ensure, Result};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fs::{self, OpenOptions};
#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use ulid::Ulid;

// Keep revisions outside the index and the replication outbox. A prepared
// change becomes visible only if its content hash matches the committed row.
const KEEP: usize = 32;
const RELATIONS: usize = 8;

#[derive(Default, Serialize, Deserialize)]
pub(crate) struct Journal {
    entries: Vec<Change>,
    truncated: bool,
    pending: Option<Change>,
}

#[derive(Serialize, Deserialize)]
struct Change {
    #[serde(default)]
    visibility: Option<String>,
    at: i64,
    before: String,
    after: String,
    previous_revision: String,
    revision: String,
    reason: Option<String>,
    verification: Option<String>,
}

fn excerpt(s: &str, n: usize) -> String {
    let mut text = redact(s).into_owned();
    if let Some((offset, _)) = text.char_indices().nth(n) {
        text.truncate(offset);
        text.push('…');
    }
    text
}

fn optional(s: Option<&str>) -> Option<String> {
    s.map(str::trim)
        .filter(|v| !v.is_empty())
        .map(|s| excerpt(s, 400))
}

fn visibility_key(scope: &str, hash: Option<&str>) -> String {
    sha256_hex(&format!("{scope}:{}", hash.unwrap_or_default()))
}

fn journal_path(root: &Path, kind: &str, id: &str) -> PathBuf {
    let key = sha256_hex(&format!("{kind}:{id}"));
    root.join(&key[..2]).join(format!("{key}.json"))
}

fn read(path: &Path, current: &str) -> Result<Journal> {
    let mut log: Journal = match fs::File::open(path) {
        Ok(file) => {
            ensure!(
                file.metadata()?.len() <= 4 * 1024 * 1024,
                "Invalid revision file"
            );
            serde_json::from_reader(file)?
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Journal::default(),
        Err(e) => return Err(e.into()),
    };
    if let Some(change) = log.pending.take() {
        if change.revision == current {
            log.entries.insert(0, change);
        }
    }
    if log.entries.len() > KEEP {
        log.entries.truncate(KEEP);
        log.truncated = true;
    }
    Ok(log)
}

pub(crate) fn memory_hash(line: &str, note: Option<&str>) -> String {
    sha256_hex(&format!(
        "{}:{line}{}",
        line.len(),
        note.unwrap_or_default()
    ))
}

#[derive(Default)]
pub(crate) struct ChangeNotes<'a> {
    pub reason: Option<&'a str>,
    pub verification: Option<&'a str>,
}

impl SqliteStore {
    pub(crate) fn record_change(
        &self,
        kind: &str,
        id: &str,
        boundary: Option<(&str, Option<&str>)>,
        before: (&str, &str),
        after: (&str, &str),
        notes: ChangeNotes<'_>,
    ) -> Result<()> {
        let ChangeNotes {
            reason,
            verification,
        } = notes;
        let Some(root) = &self.evidence_dir else {
            return Ok(());
        };
        if before.0 == after.0 && optional(reason).is_none() && optional(verification).is_none() {
            return Ok(());
        }
        let path = journal_path(root, kind, id);
        let mut history = read(&path, before.0)?;
        history.pending = Some(Change {
            visibility: boundary.map(|(scope, path)| visibility_key(scope, path)),
            at: now_ts(),
            before: excerpt(before.1, 4096),
            after: excerpt(after.1, 4096),
            previous_revision: before.0.into(),
            revision: after.0.into(),
            reason: optional(reason),
            verification: optional(verification),
        });
        fs::create_dir_all(path.parent().unwrap())?;
        let tmp = path.with_extension(format!("{}.tmp", Ulid::new()));
        let mut options = OpenOptions::new();
        options.create_new(true).write(true);
        #[cfg(unix)]
        options.mode(0o600);
        let result = (|| -> Result<()> {
            let file = options.open(&tmp)?;
            let data = serde_json::to_vec(&history)?;
            ensure!(data.len() <= 4 * 1024 * 1024, "Revision file too large");
            std::io::Write::write_all(&mut &file, &data)?;
            file.sync_all()?;
            drop(file);
            fs::rename(&tmp, &path)?;
            Ok(())
        })();
        if result.is_err() {
            let _ = fs::remove_file(tmp);
        }
        result
    }

    fn revisions(&self, kind: &str, id: &str, revision: &str) -> Result<Journal> {
        match &self.evidence_dir {
            None => Ok(Journal::default()),
            Some(root) => read(&journal_path(root, kind, id), revision),
        }
    }

    pub(crate) fn wiki_history(&self, id: &str, hash: &str) -> Result<Journal> {
        self.revisions("wiki", id, hash)
    }
}

pub(crate) struct Evidence {
    pub data: Value,
    pub session: Option<String>,
    pub note: Option<TurnAnnotation>,
}

struct Row {
    id: String,
    line: String,
    scope: String,
    hash: Option<String>,
    session: Option<String>,
    agent: String,
    mode: String,
    status: String,
    from: i64,
    until: Option<i64>,
    note: Option<TurnAnnotation>,
    extracted: bool,
    remote: bool,
    parent: Option<String>,
    wiki: Option<String>,
}

fn fetch(db: &Connection, id: &str) -> Result<Option<Row>> {
    Ok(db.query_row(
        "SELECT id,compact_line,scope,workspace_hash,source_session_id,source_agent,ingest_mode,status,
          COALESCE(valid_from,created_at),valid_to,
          CASE WHEN instr(raw_content,?2)=1 THEN substr(raw_content,1,32768)
               WHEN ingest_mode='passive' AND instr(raw_content,?3)>0 THEN substr(raw_content,1,900) END,
          parent_memory_id,consolidated_wiki_id
         FROM memories WHERE id=?1 AND status!='archived'",
        params![id,TURN_ANNOTATION_PREFIX,EXTRACTED_EVIDENCE_MARKER],
        |r| {
            let raw:Option<String>=r.get(10)?;
            let note=raw.as_deref().and_then(TurnAnnotation::from_raw);
            let line:String=r.get(1)?;
            let mut scope:String=r.get(2)?;
            let session:Option<String>=r.get(4)?;
            let hash:Option<String>=r.get(3)?;
            let extracted=raw.is_some() && note.is_none() && !id.starts_with("history-");
            if extracted && older_note_is_session_local(&scope,&line,raw.as_deref(),session.is_some()){
                scope="session".into();
            }
            Ok(Row{id:id.into(),line,scope,remote:hash.as_deref().is_some_and(|h|h.starts_with("repo:")),hash,session,
                agent:r.get(5)?,mode:r.get(6)?,status:r.get(7)?,from:r.get(8)?,until:r.get(9)?,
                note,extracted,parent:r.get(11)?,wiki:r.get(12)?})
        }).optional()?)
}

#[path = "later_change.rs"]
mod later_change;

#[path = "project_transitions.rs"]
mod transitions;
pub(crate) use transitions::{incoming_conflict, project_changes, project_record};

impl Row {
    fn explicit_raw(&self, db: &Connection) -> Result<Option<String>> {
        if self.mode != "explicit" || self.note.is_some() {
            return Ok(None);
        }
        Ok(db.query_row(
            "SELECT raw_content FROM memories WHERE id=?1",
            [&self.id],
            |r| r.get(0),
        )?)
    }

    fn revision(&self, raw: Option<&str>) -> String {
        memory_hash(
            &self.line,
            self.note
                .as_ref()
                .map(|n| n.text.as_str())
                .or(super::memory_body::MemoryBody::encoded(raw)),
        )
    }

    fn visible(&self, scope: &ProjectScope, session: Option<&str>) -> bool {
        match self.scope.as_str() {
            "project" => scope.contains(self.hash.as_deref()),
            "session" | "ephemeral" => {
                session.is_some()
                    && self.session.as_deref() == session
                    && (self.hash.is_none() || scope.contains(self.hash.as_deref()))
            }
            "global" => true,
            _ => false,
        }
    }
    fn state(&self, now: i64) -> &str {
        if self.from > now {
            "future"
        } else if self.status != "active" {
            &self.status
        } else if self.until.is_some_and(|v| v <= now) {
            "expired"
        } else {
            "current"
        }
    }
    fn summary(&self, now: i64) -> Value {
        json!({"memory_id":self.id,"text":excerpt(self.note.as_ref().map_or(&self.line,|n|&n.text),4096),
            "inferred": self.extracted || self.mode == "passive",
            "scope":self.scope,"state":self.state(now),"valid_from":self.from,"valid_to":self.until})
    }
}

// A linked note can itself have been replaced or disputed. Resolve its
// status independently, without following or exposing an out-of-scope ID.
fn linked_summary(db: &Connection, row: &Row, now: i64) -> Result<Value> {
    let mut item = row.summary(now);
    let outgoing: Option<String> = db
        .query_row(
            "SELECT relation FROM memory_replacements WHERE old_memory_id=?1",
            [&row.id],
            |r| r.get(0),
        )
        .optional()?;
    if outgoing.as_deref() == Some("conflict") || incoming_conflict(db, &row.id)? {
        item["state"] = json!("conflict");
    } else if outgoing.is_some() {
        item["state"] = json!("superseded");
    }
    Ok(item)
}

impl SqliteStore {
    pub(crate) fn evidence(
        &self,
        id: &str,
        viewer: Option<(&ProjectScope, Option<&str>)>,
    ) -> Result<Option<Evidence>> {
        let db = self.conn.lock().expect("sqlite lock poisoned");
        let visible = |r: &Row| viewer.is_none_or(|(scope, session)| r.visible(scope, session));
        let Some(item) = fetch(&db, id)?.filter(visible) else {
            return Ok(None);
        };
        let now = now_ts();
        let mut data = item.summary(now);
        let raw = item.explicit_raw(&db)?;
        if item.mode == "explicit" && item.note.is_none() {
            if let Some(body) = super::memory_body::MemoryBody::read(&item.line, raw.as_deref()) {
                data["full_content"] = json!(body.full_content);
                data["context"] = json!(body.context);
                data["gotcha"] = json!(body.gotcha);
                data["incomplete_fields"] = json!(body.incomplete_fields);
            }
        }
        let revision = item.revision(raw.as_deref());
        let mut history = self.revisions("memory", id, &revision)?;
        if viewer.is_some() {
            // Widening a note's scope must never publish its private history.
            let key = visibility_key(&item.scope, item.hash.as_deref());
            history
                .entries
                .retain(|change| change.visibility.as_deref() == Some(&key));
        }
        let latest = history
            .entries
            .first()
            .filter(|entry| entry.revision == revision);
        let mut basis = if item.extracted || item.mode == "passive" {
            "inference"
        } else if item.note.is_some() {
            "annotation"
        } else {
            "recorded"
        };
        if let Some(change) = latest {
            basis = if change.verification.is_some() {
                "reviewed"
            } else {
                "edited"
            };
        }
        data["history"] = json!(history);
        data["basis"] = json!(basis);
        data["revision"] = json!(revision);
        data["scope"] = json!(item.scope);
        data["agent"] = json!(item.agent);
        data["session_id"] = json!(item.session);
        data["turn_index"] = json!(item.note.as_ref().map(|n| n.turn_index));
        data["role"] = json!(item.note.as_ref().and_then(|n| n.role.as_deref()));
        // Synced IDs are namespaced. Resolve the actual device from its
        // recorded origin after checking visibility, never from the caller's ID.
        let origin: Option<String> = if id.contains(':') && db.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='sync_origins')",
            [], |r| r.get::<_, bool>(0),
        )? {
            db.query_row(
                "SELECT machine_id FROM sync_origins WHERE entity_type='memory' AND entity_id=?1",
                [id], |r| r.get(0),
            ).optional()?
        } else {
            None
        };
        if let Some(machine) = &origin {
            data["source_machine_id"] = json!(machine);
        }
        data["source_status"] = json!(if item.remote || origin.is_some() {
            "offline"
        } else if item.session.is_some() {
            "session_only"
        } else {
            "unrecorded"
        });
        let mut next = vec![];
        let mut seen = vec![id.to_string()];
        for _ in 0..RELATIONS {
            let link=db.query_row(
                "SELECT new_memory_id,relation,substr(evidence,1,400),created_at FROM memory_replacements WHERE old_memory_id=?1",
                [seen.last().unwrap()],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?,r.get::<_,i64>(3)?))).optional()?;
            let Some((target, relation, reason, at)) = link else {
                break;
            };
            if seen.contains(&target) {
                break;
            }
            let Some(row) = fetch(&db, &target)?.filter(visible) else {
                break;
            };
            let mut link = linked_summary(&db, &row, now)?;
            link["relation"] = json!(relation);
            link["reason"] = json!(excerpt(&reason, 400));
            link["at"] = json!(at);
            next.push(link);
            seen.push(target);
        }
        let incomplete = next
            .last()
            .is_some_and(|last| last["state"] == "superseded");
        if let Some(first) = next.first() {
            data["state"] = json!(if first["relation"] == "conflict" {
                "conflict"
            } else {
                "superseded"
            });
        } else if let Some(parent) = &item.parent {
            if let Some(row) = fetch(&db, parent)?.filter(visible) {
                let mut link = linked_summary(&db, &row, now)?;
                link["relation"] = json!("compacted");
                next.push(link);
            }
        }
        for step in &mut next {
            step["requires_review"] = json!(
                step["state"] != "current"
                    || step["relation"] != "update"
                    || step["inferred"] == true
                    || data["inferred"] == true
            );
        }
        data["next"] = json!(next);
        // Bound the walk per target, independently of the age of the change.
        let mut q=db.prepare(
            "SELECT old_memory_id,relation,substr(evidence,1,400),created_at FROM memory_replacements
             WHERE new_memory_id=?1 ORDER BY created_at DESC LIMIT ?2")?;
        let mut previous = vec![];
        let mut cursor = q.query(params![id, RELATIONS + 1])?;
        let mut scanned = 0;
        while let Some(r) = cursor.next()? {
            scanned += 1;
            let old: String = r.get(0)?;
            if let Some(row) = fetch(&db, &old)?.filter(visible) {
                let mut link = linked_summary(&db, &row, now)?;
                link["at"] = json!(r.get::<_, i64>(3)?);
                link["relation"] = json!(r.get::<_, String>(1)?);
                link["reason"] = json!(excerpt(&r.get::<_, String>(2)?, 400));
                previous.push(link);
            }
        }
        let partial = scanned > RELATIONS || incomplete || next.len() == RELATIONS;
        if incoming_conflict(&db, id)? {
            data["state"] = json!("conflict");
        }
        previous.truncate(RELATIONS);
        // Do not promote a guess, a conflict, or an incomplete history into a decision.
        if let Some(links) = data["next"].as_array().filter(|v| !v.is_empty()) {
            let disputed = data["state"] == "conflict"
                || links
                    .iter()
                    .any(|link| link["relation"] == "conflict" || link["state"] == "conflict");
            let inferred =
                data["inferred"] == true || links.iter().any(|link| link["inferred"] == true);
            let resolution = if disputed {
                "conflict"
            } else if partial {
                "partial"
            } else if links.iter().any(|link| link["relation"] != "update")
                || links.last().is_none_or(|link| link["state"] != "current")
            {
                "historical"
            } else if inferred {
                "inferred"
            } else {
                "updated"
            };
            data["resolution"] = json!(resolution);
        }
        data["previous"] = json!(previous);
        data["partial"] = json!(partial);
        let mut pages=db.prepare("SELECT id,slug,title,scope,workspace_hash FROM wiki_pages
            WHERE id IN (SELECT dst_id FROM synapses WHERE src_type='memory' AND src_id=?1
            AND dst_type='wiki' AND edge_type='distilled_to' LIMIT 8) AND rel_path NOT GLOB '.amem-trash/*'
            UNION SELECT id,slug,title,scope,workspace_hash FROM wiki_pages WHERE id=?2 AND rel_path NOT GLOB '.amem-trash/*'")?;
        let mut links = pages.query(params![id, item.wiki])?;
        let mut wikis = vec![];
        while let Some(r) = links.next()? {
            let slug: String = r.get(1)?;
            let scope: String = r.get(3)?;
            let hash: Option<String> = r.get(4)?;
            if viewer.is_none_or(|(v, _)| v.wiki(&slug, &scope, hash.as_deref())) {
                wikis.push(json!({"wiki_id":r.get::<_,String>(0)?,"slug":slug,"title":excerpt(&r.get::<_,String>(2)?,160)}));
            }
        }
        data["wikis"] = json!(wikis);
        // A later transcript is a reason to recheck, not a signed revision.
        if data["state"] == "current" {
            if let Some(reference) = later_change::check(&db, &item)? {
                data["state"] = json!("needs_review");
                data["requires_review"] = json!(true);
                data["review_reason"] = json!("later_change");
                data["later_evidence"] = reference;
            }
        }
        Ok(Some(Evidence {
            session: item.session,
            note: item.note,
            data,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::{journal_path, read, SqliteStore, TurnAnnotation, Ulid, KEEP};
    use crate::protocol::types::MemoryEdit;
    use crate::storage::sqlite::{MemoryInput, SemanticAction};
    use std::fs;
    use std::path::Path;

    fn journal_store() -> (SqliteStore, std::path::PathBuf) {
        let root = std::env::temp_dir().join(format!("evidence-{}", Ulid::new()));
        let mut store = SqliteStore::open(Path::new(":memory:")).unwrap();
        store.evidence_dir = Some(root.clone());
        (store, root)
    }

    #[test]
    fn legacy_annotation_stays_private_and_is_not_promoted_to_signed() {
        let store = SqliteStore::open(Path::new(":memory:")).unwrap();
        store
            .upsert_session("s", "codex", None, None, None, "active")
            .unwrap();
        let mut note = TurnAnnotation::from_raw(
            r#"amem:turn-note:v1:{"turn_index":1,"text":"private","evidence":"old"}"#,
        )
        .unwrap();
        let id = store
            .save_turn_annotation("s", &note, "sign")
            .unwrap()
            .unwrap()
            .memory_id;
        note.signature = Some("sign".into());
        note.role = Some("user".into());
        assert_eq!(
            store
                .save_turn_annotation("s", &note, "sign")
                .unwrap()
                .unwrap()
                .memory_id,
            id
        );
        let scope = store.projects.scope(None);
        for other in [None, Some("another")] {
            assert!(store
                .evidence(&id, Some((&scope, other)))
                .unwrap()
                .is_none());
        }
        let saved = store
            .evidence(&id, Some((&scope, Some("s"))))
            .unwrap()
            .unwrap();
        assert!(saved.note.unwrap().signature.is_none());
        assert_eq!(saved.data["basis"], "annotation");
    }

    #[test]
    fn revision_is_checked_and_original_turn_is_retained() {
        let (store, root) = journal_store();
        store
            .upsert_session("s", "codex", Some("project/a"), None, None, "active")
            .unwrap();
        let note = TurnAnnotation {
            turn_index: 1,
            text: "old".into(),
            evidence: "source".into(),
            signature: Some("abc".into()),
            role: Some("user".into()),
        };
        let id = store
            .save_turn_annotation("s", &note, "abc")
            .unwrap()
            .unwrap()
            .memory_id;
        let rev = store.editable_memory(&id).unwrap().unwrap().revision;
        let edit = || MemoryEdit {
            expected_revision: rev.clone(),
            text: "new".into(),
            context: None,
            gotcha: None,
            reason: Some("why".into()),
            verification: Some("test".into()),
        };
        assert!(store.edit_memory_content(&id, edit()).unwrap());
        assert!(!store.edit_memory_content(&id, edit()).unwrap());
        let item = store.evidence(&id, None).unwrap().unwrap();
        assert_eq!(item.note.unwrap().signature.as_deref(), Some("abc"));
        assert_eq!(item.data["basis"], "reviewed");
        let log = item.data["history"]["entries"].as_array().unwrap();
        assert_eq!(log.len(), 1);
        assert_eq!(log[0]["before"], "old");
        assert_eq!(log[0]["after"], "new");
        assert_eq!(log[0]["reason"], "why");
        assert_eq!(log[0]["verification"], "test");
        assert!(store
            .evidence(
                &id,
                Some((&store.projects.scope(Some("project/b")), Some("s")))
            )
            .unwrap()
            .is_none());
        store
            .update_memory(&id, None, Some("global"), None, None)
            .unwrap();
        let outside = store.projects.scope(Some("project/b"));
        let wider = store
            .evidence(&id, Some((&outside, None)))
            .unwrap()
            .unwrap();
        assert!(wider.data["history"]["entries"]
            .as_array()
            .unwrap()
            .is_empty());
        let file = journal_path(&root, "memory", &id);
        assert!(read(&file, &rev).unwrap().entries.is_empty());
        fs::write(&file, b"truncated").unwrap();
        assert!(store.evidence(&id, None).is_err());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn old_decision_links_to_replacement_both_ways() {
        let store = SqliteStore::open(Path::new(":memory:")).unwrap();
        let fact = |line| MemoryInput {
            compact_code: "PC5D",
            compact_line: line,
            raw_content: line,
            scope: "project",
            workspace_path: Some("same-project"),
            source_agent: "codex",
            source_session_id: None,
            ingest_mode: "passive",
            importance: 0.7,
            keywords: &[],
        };
        let first = store
            .write_passive_memory(&fact("[PC5D] F:port 8010"), None, SemanticAction::Insert)
            .unwrap()
            .memory_id;
        let second = store
            .write_passive_memory(
                &fact("[PC5D] F:port 8123"),
                None,
                SemanticAction::Replace {
                    prior: &first,
                    relation: "update",
                    evidence: "port taken",
                },
            )
            .unwrap()
            .memory_id;
        let scope = store.projects.scope(Some("same-project"));
        let get = |id: &str| {
            store
                .evidence(id, Some((&scope, None)))
                .unwrap()
                .unwrap()
                .data
        };
        assert_eq!(get(&first)["state"], "superseded");
        assert_eq!(get(&first)["next"][0]["memory_id"], second);
        assert_eq!(get(&second)["previous"][0]["reason"], "port taken");
        assert_eq!(get(&second)["state"], "current");
        assert_eq!(get(&first)["resolution"], "inferred");
        let third = store
            .write_passive_memory(
                &fact("[PC5D] F:port 8234"),
                None,
                SemanticAction::Replace {
                    prior: &second,
                    relation: "conflict",
                    evidence: "disputed",
                },
            )
            .unwrap()
            .memory_id;
        let chain = get(&first);
        assert_eq!(chain["next"][0]["state"], "conflict");
        assert_eq!(chain["next"][1]["state"], "conflict");
        assert_eq!(chain["resolution"], "conflict");
        assert_eq!(get(&third)["state"], "conflict");
        store
            .update_memory(&second, None, Some("session"), None, None)
            .unwrap();
        assert!(get(&first)["next"].as_array().unwrap().is_empty());
        assert!(!get(&first).to_string().contains("8123"));
        assert!(!get(&first).to_string().contains("8234"));
        assert!(get(&first)["resolution"].is_null());
    }

    #[test]
    fn wiki_summary_versions_are_bounded_and_distinct_from_notes() {
        let (store, root) = journal_store();
        let mut id = String::new();
        for i in 0..=KEEP + 1 {
            let v = i.to_string();
            id = store
                .upsert_wiki_page(
                    &crate::wiki::parser::ParsedWikiPage {
                        slug: "a".to_owned(),
                        rel_path: "a.md".to_owned(),
                        title: "A".to_owned(),
                        compact_summary: v.to_owned(),
                        scope: "global".to_owned(),
                        headings: Vec::new(),
                        content_sha256: v.to_owned(),
                        tags: [].to_vec(),
                        wikilinks: Vec::new(),
                    },
                    None,
                )
                .unwrap()
                .0;
        }
        let history = store.wiki_history(&id, &(KEEP + 1).to_string()).unwrap();
        assert!(history.truncated);
        assert_eq!(history.entries.len(), KEEP);
        assert_eq!(history.entries[0].before, KEEP.to_string());
        assert!(!journal_path(&root, "memory", &id).exists());
        fs::remove_dir_all(root).unwrap();
    }
}
