use rusqlite::{Connection, OpenFlags};
use serde_json::Value;
use std::path::Path;

pub(super) fn session_key(path: &Path) -> Option<&str> {
    let id = path.file_stem()?.to_str()?;
    if path.extension()? != "jsonl"
        || path.parent()?.file_name()? != id
        || path.ancestors().nth(2)?.file_name()? != "agent-transcripts"
    {
        return None;
    }
    // The desktop export uses UUID directory and file names.
    let valid = id.len() == 36
        && id.bytes().enumerate().all(|(index, byte)| {
            if matches!(index, 8 | 13 | 18 | 23) {
                byte == b'-'
            } else {
                byte.is_ascii_hexdigit()
            }
        });
    valid.then_some(id)
}

pub(super) fn dialogue(record: &Value) -> (Option<&str>, Option<String>, Option<i64>) {
    let role = record["role"]
        .as_str()
        .filter(|role| matches!(*role, "user" | "assistant"));
    let Some(content) = record.pointer("/message/content").and_then(Value::as_array) else {
        return (role, None, None);
    };
    let mut timestamp = None;
    let text = content
        .iter()
        .filter(|part| part["type"] == "text")
        .filter_map(|part| part["text"].as_str())
        .filter_map(|text| {
            if role != Some("user") {
                return Some(text);
            }
            let (body, time) = user_text(text);
            timestamp = time.or(timestamp);
            body
        })
        .collect::<Vec<_>>()
        .join("\n");
    (
        role,
        role.and_then(|_| super::adapters::transcript_text(&text)),
        timestamp,
    )
}

fn user_text(text: &str) -> (Option<&str>, Option<i64>) {
    let mut body = text.trim();
    for tag in [
        "manually_attached_skills",
        "available_subagent_types",
        "dynamic_tools",
    ] {
        if body.starts_with(&format!("<{tag}>")) {
            let Some((_, rest)) = body.split_once(&format!("</{tag}>")) else {
                return (None, None);
            };
            body = rest.trim_start();
        }
    }
    let mut timestamp = None;
    if let Some((stamp, rest)) = body
        .strip_prefix("<timestamp>")
        .and_then(|part| part.split_once("</timestamp>"))
    {
        timestamp = parse_timestamp(stamp.trim());
        body = rest.trim_start();
    }
    if let Some(query) = body.strip_prefix("<user_query>") {
        body = query
            .rsplit_once("</user_query>")
            .map_or(query, |(query, _)| query)
            .trim();
    }
    ((!body.is_empty()).then_some(body), timestamp)
}

fn parse_timestamp(stamp: &str) -> Option<i64> {
    let (datetime, zone) = stamp.strip_suffix(')')?.rsplit_once(" (UTC")?;
    let offset = if zone.is_empty() {
        0
    } else {
        let hours: i32 = zone.split(':').next()?.parse().ok()?;
        let minutes: i32 = match zone.split_once(':') {
            Some((_, minutes)) => minutes.parse().ok()?,
            None => 0,
        };
        if hours.unsigned_abs() >= 24 || !(0..60).contains(&minutes) {
            return None;
        }
        let sign = if zone.starts_with('-') { -1 } else { 1 };
        hours * 3600 + sign * minutes * 60
    };
    chrono::NaiveDateTime::parse_from_str(datetime, "%A, %b %e, %Y, %I:%M %p")
        .ok()?
        .and_local_timezone(chrono::FixedOffset::east_opt(offset)?)
        .single()
        .map(|time| time.timestamp())
}

fn host_root(path: &Path) -> Option<&Path> {
    let projects = path.ancestors().nth(4)?;
    if projects.file_name()? == "projects" {
        projects.parent()
    } else {
        None
    }
}

fn read_metadata(db_path: &Path, key: &str) -> Option<Value> {
    let db = Connection::open_with_flags(db_path, OpenFlags::SQLITE_OPEN_READ_ONLY).ok()?;
    db.busy_timeout(std::time::Duration::ZERO).ok()?;
    let value: Vec<u8> = db
        .query_row(
            "SELECT CAST(value AS BLOB) FROM ItemTable WHERE key = ?1",
            [key],
            |row| row.get(0),
        )
        .ok()?;
    serde_json::from_slice(&value).ok()
}

pub(super) fn workspace(path: &Path, id: &str) -> Option<String> {
    let metadata = read_metadata(
        &host_root(path)?.join("data.sqlite"),
        &format!("agentHostDaemon:execConfig:{id}"),
    )?;
    metadata["workspacePaths"]
        .as_array()?
        .iter()
        .find_map(|value| {
            let folder = value.as_str()?;
            Path::new(folder).is_absolute().then(|| folder.to_owned())
        })
}

pub(crate) fn title(path: &Path) -> Option<String> {
    let id = session_key(path)?;
    let db = host_root(path)?
        .join("sessions")
        .join(id)
        .join("session.sqlite");
    read_metadata(&db, "agentHost:listingProjection")?["title"]
        .as_str()
        .map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collector::adapters::{parse_log_delta, read_transcript};
    use std::io::Write;

    #[test]
    fn desktop_transcripts_keep_cursor_identity_and_tail_only_dialogue() {
        let root = std::env::temp_dir().join(format!("amem-grok-build-{}", ulid::Ulid::new()));
        let id = "7f1a2050-2f2d-4e27-b744-cb08186c59f3";
        let dir = root.join("projects/fixture/agent-transcripts").join(id);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(format!("{id}.jsonl"));
        let db = Connection::open(root.join("data.sqlite")).unwrap();
        db.execute(
            "CREATE TABLE ItemTable (key TEXT PRIMARY KEY, value TEXT)",
            [],
        )
        .unwrap();
        let workspace = root.join("Example Project");
        let metadata = serde_json::json!({"workspacePaths": [workspace]});
        db.execute(
            "INSERT INTO ItemTable VALUES (?1, ?2)",
            [
                format!("agentHostDaemon:execConfig:{id}"),
                metadata.to_string(),
            ],
        )
        .unwrap();
        let mut file = std::fs::File::create(&path).unwrap();
        for row in [
            r#"{"role":"user","message":{"content":[{"type":"text","text":"<available_subagent_types>internal</available_subagent_types>"},{"type":"text","text":"<timestamp>Monday, Nov 16, 2026, 5:18 PM (UTC+8)</timestamp>\n<user_query>排查上传延迟</user_query>"}]}}"#,
            r#"{"role":"assistant","message":{"content":[{"type":"tool_use","input":{"text":"internal"}}]}}"#,
            r#"{"role":"assistant","message":{"content":[{"type":"text","text":"已定位队列等待"}]}}"#,
        ] {
            writeln!(file, "{row}").unwrap();
        }
        let parsed = parse_log_delta("grok-build", &path, 0).unwrap();
        assert_eq!(parsed.session_id, format!("cursor:{id}"));
        assert_eq!(parsed.workspace_path.as_deref(), workspace.to_str());
        assert_eq!(parsed.mission.as_deref(), Some("排查上传延迟"));
        assert_eq!(parsed.chunks, ["排查上传延迟", "已定位队列等待"]);
        let turns = read_transcript("grok-build", &path, &parsed.session_id).unwrap();
        assert_eq!(turns.len(), 2);
        assert_eq!(turns[0].timestamp, Some(1_794_820_680));
        let appended =
            r#"{"role":"assistant","message":{"content":[{"type":"text","text":"已验证修复"}]}}"#;
        writeln!(file, "{appended}").unwrap();
        let tail = parse_log_delta("grok-build", &path, parsed.new_offset).unwrap();
        assert_eq!(tail.session_id, parsed.session_id);
        assert_eq!(tail.chunks, ["已验证修复"]);
        assert!(tail.mission.is_none());
        assert!(session_key(&dir.join("subagents").join(format!("{id}.jsonl"))).is_none());
        drop(file);
        drop(db);
        std::fs::remove_dir_all(root).unwrap();
    }
}
