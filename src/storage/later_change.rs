//! A concrete change in a later project session can invalidate a recommendation.
//! Surface a pointer to that turn. Never edit, revoke or grant anything from prose.
use super::{fetch, Row, SqliteStore};
use crate::config::workspace_hash;
use crate::protocol::types::MemoryHit;
use crate::storage::chain::{HAS_NATIVE_SESSION, PRIMARY_SESSION};
use anyhow::Result;
use regex::Regex;
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use std::sync::LazyLock;

fn targets(line: &str) -> impl Iterator<Item = &str> {
    static NAME: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?:[「“｢《\x60]([A-Za-z]:[\\/][^\x60「」“”《》\r\n]{2,200})[」”｣》\x60]|[「“｢《\x60]([\p{Han}a-zA-Z0-9_.-]{3,56})[」”｣》\x60]|([A-Za-z][A-Za-z0-9]+(?:[-_.][a-zA-Z0-9]+)+))").unwrap()
    });
    let fact = line.split(" | ").next().unwrap_or(line);
    NAME.captures_iter(fact)
        .filter_map(|m| {
            m.get(1)
                .or_else(|| m.get(2))
                .or_else(|| m.get(3))
                .map(|v| v.as_str())
        })
        .take(2)
}

fn confirmed(text: &str, target: &str) -> bool {
    static AFTER: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)^[\x60」”》\s|:：*]*(?:v?\d+(?:\.\d+){1,3}[\s|]*)?(?:现?已(?:经)?(?:被)?(?:移除|删除|废弃|停用|下线|撤销|弃用|作废|替换为|改为)|不再使用|(?:was |is |has been )(?:removed|retired|disabled|replaced|decommissioned)\b)").unwrap()
    });
    static BEFORE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)(?:现?已(?:经)?(?:移除|删除|停用|下线|废弃|弃用|撤销)|不再使用|(?:have |has |was )?(?:removed|retired|decommissioned) )[\s\x60「“《*]*$").unwrap()
    });
    let lower = text.to_ascii_lowercase();
    let target = target.to_ascii_lowercase();
    let part = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.');
    lower.match_indices(&target).any(|(pos, name)| {
        let left = &lower[..pos];
        let right = &lower[pos + name.len()..];
        if left.ends_with(part) || right.starts_with(part) {
            return false;
        }
        let sep = |c| matches!(c, '\n' | '。' | '！' | '；' | ';');
        let before = left.rsplit(sep).next().unwrap_or("");
        let after = right.split(sep).next().unwrap_or("");
        if [
            "如果",
            "假设",
            "是否",
            "计划",
            "准备",
            "尚未",
            "并未",
            "并非",
            "没有",
            "不要",
            "不能说",
            "无法确认",
            "还没",
            "也许",
            "例如",
            "模拟",
            "未确认",
            "示例",
            "not ",
            "if ",
            "would ",
            "should ",
        ]
        .iter()
        .any(|s| before.contains(s))
            || after.contains(['?', '？'])
        {
            return false;
        }
        if after.contains("失败") || before.contains("失败") {
            return false;
        }
        let tail = after.trim_start_matches([' ', '\x60', '」', '”', '》', '*']);
        AFTER.find(after).is_some_and(|m| {
            let rest = &after[m.end()..];
            rest.is_empty()
                || m.as_str().ends_with('为')
                || rest.starts_with([
                    ' ', '|', ',', '，', '、', '.', '!', ':', '：', ')', '）', '*',
                ])
        }) || (BEFORE.is_match(before)
            && (tail.is_empty()
                || tail.starts_with(['，', ',', '、', '|', '：', ':', '）', ')', '.', '!'])))
    })
}

// A directory can exist while being too broad to use as the active data
// location. Require an explicit report, not just a path in a file link.
fn more_specific_data_dir(text: &str, target: &str) -> bool {
    static LOCATION: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
        r"(?:数据库|数据目录|数据文件夹)(?:实际|目前|现在)?(?:位于|在|为|是|已迁至|已改到)\s*[\x60「“]?([a-z]:/[^，。；\s\x60」”]+)"
    ).unwrap()
    });
    let root = target.replace('\\', "/").to_ascii_lowercase();
    let normalized = text.replace('\\', "/").to_ascii_lowercase();
    normalized.split(['\n', '。', '；']).any(|sentence| {
        if [
            "如果",
            "计划",
            "假设",
            "是否",
            "没有",
            "不是",
            "不在",
            "并非",
            "未确认",
            "示例",
            "可能",
            "备份",
            "临时",
            "测试库",
            "失败",
            "准备",
            "？",
            "?",
            "..",
            "比如",
            "应该",
            "打算",
            "建议",
            "尚未",
            "无法确认",
        ]
        .iter()
        .any(|s| sentence.contains(s))
        {
            return false;
        }
        LOCATION.captures_iter(sentence).any(|m| {
            let dir = m[1].trim_end_matches('/');
            dir.strip_prefix(root.trim_end_matches('/'))
                .is_some_and(|suffix| {
                    suffix.starts_with('/')
                        && suffix.len() > 1
                        && !dir.rsplit('/').next().unwrap_or_default().contains('.')
                })
        })
    })
}

pub(super) fn check(db: &Connection, item: &Row) -> Result<Option<Value>> {
    if item.scope != "project" || item.remote || item.from <= 0 {
        return Ok(None);
    }
    let Some(hash) = item.hash.as_deref() else {
        return Ok(None);
    };
    let line = item.note.as_ref().map_or(item.line.as_str(), |n| &n.text);
    for name in targets(line) {
        let is_path = name.as_bytes().get(1) == Some(&b':');
        let data_dir = is_path
            && ["数据目录", "数据文件夹", "数据库"]
                .iter()
                .any(|label| line.split(" | ").next().unwrap_or(line).contains(label));
        let phrase = if is_path {
            format!(
                "\"{}\" OR \"{}\"",
                name.replace('\\', "/").replace('"', "\"\""),
                name.replace('/', "\\").replace('"', "\"\"")
            )
        } else {
            format!("\"{name}\"")
        };
        // Bound postings *before* filtering. A common identifier cannot fan out into
        // an unbounded scan. Only disclose the reference, never the indexed body.
        let mut q = db.prepare_cached(&format!(
            "WITH hits AS MATERIALIZED (
                SELECT session_id,turn_index,substr(body,1,4096) AS passage
                FROM session_turns_fts WHERE session_turns_fts MATCH ?1 ORDER BY rowid DESC LIMIT 48)
             SELECT s.session_id,h.turn_index,h.passage,s.workspace_path
             FROM hits h JOIN sessions s ON s.session_id=h.session_id
             WHERE s.workspace_hash=?2 AND s.workspace_path IS NOT NULL
             AND (s.started_at>?3 OR (s.session_id=?4 AND h.turn_index>?5 AND s.last_active_at>=?3))
             AND {PRIMARY_SESSION} AND {HAS_NATIVE_SESSION}
             ORDER BY s.started_at DESC, h.turn_index DESC"
        ))?;
        let mut rows = q.query(params![
            phrase,
            hash,
            item.from,
            item.session,
            item.note.as_ref().map(|n| n.turn_index)
        ])?;
        while let Some(r) = rows.next()? {
            let path: String = r.get(3)?;
            let body: String = r.get(2)?;
            if (confirmed(&body, name) || (data_dir && more_specific_data_dir(&body, name)))
                && workspace_hash(Some(&path)).as_deref() == Some(hash)
            {
                return Ok(Some(json!({"session_id":r.get::<_,String>(0)?,
                  "turn_index":r.get::<_,i64>(1)?})));
            }
        }
    }
    Ok(None)
}

impl SqliteStore {
    pub(in crate::storage) fn reported_change(query: &str, passage: &str) -> bool {
        targets(query).any(|name| name == query && confirmed(passage, name))
    }

    pub(crate) fn exclude_changed_targets(&self, hits: &mut Vec<MemoryHit>) -> Result<()> {
        let mut rejected = Vec::new();
        for hit in hits
            .iter()
            .filter(|h| h.scope == "project" && targets(&h.compact_line).next().is_some())
        {
            let db = self.conn.lock().expect("sqlite lock poisoned");
            if let Some(item) = fetch(&db, &hit.memory_id)? {
                if check(&db, &item)?.is_some() {
                    rejected.push(hit.memory_id.clone());
                }
            }
        }
        hits.retain(|hit| !rejected.contains(&hit.memory_id));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collector::adapters::TranscriptTurn;
    use std::path::Path;
    #[test]
    fn data_location_must_be_a_new_report_about_the_same_root() {
        let root = r"D:\Folder\Main";
        assert_eq!(
            targets(r"以 `D:\Folder\Main` 作为数据目录 | G: 避开 `D:\Old`").collect::<Vec<_>>(),
            vec![root]
        );
        assert!(more_specific_data_dir(
            r"确认数据库在 `d:/folder/main/active/data`。",
            root
        ));
        for case in [
            r"数据库在 D:\Folder\Main",
            r"数据库在 D:\Folder\Main2\data",
            r"数据库在 D:\Folder\Main\other 吗？",
            r"备份数据库在 D:\Folder\Main\archive",
            r"如果数据目录为 D:\Folder\Main\temp",
            r"程序在 D:\Folder\Main\bin",
            r"数据库在 D:\Folder\Main\memory.db",
            r"数据库在 D:\Folder\Main\..\Other",
        ] {
            assert!(!more_specific_data_dir(case, root), "{case}");
        }
    }
    #[test]
    fn require_a_concrete_report_about_the_exact_subject() {
        for s in [
            "旧 blue-prod 0.1.5 | 已移除 |",
            "已停用 \x60blue-prod\x60。",
            "Blue-prod was retired.",
        ] {
            assert!(confirmed(s, "blue-prod"), "{s}");
        }
        for s in [
            "blue-prod-b 已移除",
            "blue-prod 是否已删除？",
            "blue-prod 没有删除",
            "如果 blue-prod 已移除",
            "我会移除 blue-prod",
            "已删除 blue-prod 的文档",
            "blue-prod-2 was removed",
            "blue-prod was not removed",
            "已移除 blue-prod 失败",
            "blue-prod 已删除文档",
            "不能说 blue-prod 已移除",
            "是否已删除 blue-prod？",
        ] {
            assert!(!confirmed(s, "blue-prod"), "{s}");
        }
    }
    #[test]
    fn later_change_is_scoped_ordered_and_non_destructive() {
        let store = SqliteStore::open(Path::new(":memory:")).unwrap();
        let hash = workspace_hash(Some("D:/One")).unwrap();
        store.conn.lock().unwrap().execute("INSERT INTO memories(id,compact_code,compact_line,content_sha256,scope,workspace_hash,workspace_path,source_agent,created_at,updated_at,last_accessed_at) VALUES ('a','[PC5D]','Use blue-prod','a','project',?1,'D:/One','codex',20,20,20)",[hash]).unwrap();
        for (id, path, at) in [
            ("old", "D:/One", 10),
            ("other", "D:/Two", 40),
            ("new", "D:/One", 30),
        ] {
            store
                .upsert_session(id, "qoder", Some(path), Some("release"), None, "idle")
                .unwrap();
            store
                .conn
                .lock()
                .unwrap()
                .execute(
                    "UPDATE sessions SET started_at=?1 WHERE session_id=?2",
                    params![at, id],
                )
                .unwrap();
            let turn = TranscriptTurn {
                turn_index: 2,
                role: "assistant".into(),
                timestamp: Some(at),
                text: "blue-prod 已移除。".into(),
            };
            store
                .index_transcript(id, "test.jsonl", "r1", &[turn])
                .unwrap();
            let e = store.evidence("a", None).unwrap().unwrap().data;
            if id == "new" {
                assert_eq!(e["state"], "needs_review");
                assert_eq!(e["later_evidence"]["session_id"], "new");
                assert_eq!(e["later_evidence"]["turn_index"], 2);
            } else {
                assert_eq!(e["state"], "current");
            }
        }
        let rows = ["准备移除 blue-prod。", "旧 blue-prod 0.1.5 | 已移除 |"]
            .into_iter()
            .enumerate()
            .map(|(i, text)| TranscriptTurn {
                turn_index: i + 3,
                role: "assistant".into(),
                timestamp: None,
                text: text.into(),
            })
            .collect::<Vec<_>>();
        store
            .index_transcript("new", "test.jsonl", "r1.5", &rows)
            .unwrap();
        let hits = store
            .raw_session_matches("blue-prod", Some("D:/One"), None)
            .unwrap();
        assert!(hits[0].rolling_digest.contains("已移除"));
        store
            .index_transcript("new", "test.jsonl", "r2", &[])
            .unwrap();
        assert_eq!(
            store.evidence("a", None).unwrap().unwrap().data["state"],
            "current"
        );
    }
}
