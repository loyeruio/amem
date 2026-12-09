use anyhow::{bail, Result};
use rusqlite::{params, Connection, OpenFlags, TransactionBehavior};
use serde::Serialize;
use std::{
    collections::{BTreeMap, HashSet},
    path::Path,
    time::Duration,
};

#[derive(Default, Serialize)]
struct MergeReport {
    apply: bool,
    inspected: usize,
    already_present: usize,
    without_evidence: usize,
    eligible: usize,
    merged: usize,
    by_agent: BTreeMap<String, usize>,
    memories: crate::storage::archive::MemoryRecovery,
}

pub(crate) fn merge(archive: &Path, target: &Path, apply: bool) -> Result<()> {
    let archive = archive.canonicalize()?;
    let target = target.canonicalize()?;
    if archive == target {
        bail!("archive and target must be different databases");
    }
    let source = Connection::open_with_flags(archive, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let mode = if apply {
        OpenFlags::SQLITE_OPEN_READ_WRITE
    } else {
        OpenFlags::SQLITE_OPEN_READ_ONLY
    };
    let mut destination = Connection::open_with_flags(target, mode)?;
    destination.busy_timeout(Duration::from_secs(3))?;
    destination.pragma_update(None, "foreign_keys", true)?;
    let behavior = if apply {
        TransactionBehavior::Immediate
    } else {
        TransactionBehavior::Deferred
    };
    let tx = destination.transaction_with_behavior(behavior)?;
    let mut report = MergeReport {
        apply,
        ..MergeReport::default()
    };
    let mut sources_restored = HashSet::new();
    {
        let mut entries = source.prepare(
            "SELECT session_id, agent_product, workspace_path, mission, rolling_digest, started_at, last_active_at
             FROM sessions ORDER BY session_id",
        )?;
        let mut known = tx.prepare("SELECT EXISTS (SELECT 1 FROM sessions WHERE session_id=?1)")?;
        let mut insert = if apply {
            Some(tx.prepare(
                "INSERT INTO sessions (session_id,agent_product,workspace_hash,workspace_path,mission,rolling_digest,status,started_at,last_active_at)
                 VALUES (?1,?2,?3,?4,?5,?6,'closed',?7,?8)
                 ON CONFLICT(session_id) DO NOTHING",
            )?)
        } else {
            None
        };
        let mut rows = entries.query([])?;
        while let Some(row) = rows.next()? {
            report.inspected += 1;
            let id: String = row.get(0)?;
            if known.query_row([&id], |row| row.get::<_, bool>(0))? {
                report.already_present += 1;
                continue;
            }
            let agent: String = row.get(1)?;
            let workspace: Option<String> = row.get(2)?;
            let mission =
                crate::quality::session_digest(&row.get::<_, String>(3)?).unwrap_or_default();
            let digest =
                crate::quality::session_digest(&row.get::<_, String>(4)?).unwrap_or_default();
            let started: i64 = row.get(5)?;
            let last_active: i64 = row.get(6)?;
            if (mission.is_empty() && digest.is_empty()) || last_active < started || id.is_empty() {
                report.without_evidence += 1;
                continue;
            }
            report.eligible += 1;
            *report.by_agent.entry(agent.clone()).or_default() += 1;
            sources_restored.insert(id.clone());
            if let Some(insert) = &mut insert {
                let scope = crate::config::workspace_hash(workspace.as_deref());
                report.merged += insert.execute(params![
                    id,
                    agent,
                    scope,
                    workspace,
                    mission,
                    digest,
                    started,
                    last_active
                ])?;
            }
        }
    }
    report.memories =
        crate::storage::archive::recover_memories(&source, &tx, apply, sources_restored)?;
    tx.commit()?;
    println!("{}", serde_json::to_string_pretty(&report)?);
    Ok(())
}
