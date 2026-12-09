use crate::config::db_path;
use crate::storage::history::{HistoryImport, HistorySession};
use crate::storage::sqlite::SqliteStore;
use anyhow::{Context, Result};
use std::fs::File;
use std::io::{self, BufRead, BufReader};
use std::path::Path;

pub(crate) fn import(path: Option<&Path>) -> Result<()> {
    let store = SqliteStore::open(&db_path())?;
    if let Some(path) = path {
        load(BufReader::new(File::open(path)?), &store)?;
    } else {
        load(io::stdin().lock(), &store)?;
    }
    Ok(())
}

pub(crate) fn optimize() -> Result<()> {
    let path = db_path();
    anyhow::ensure!(path.is_file(), "History database was not found");
    let report = SqliteStore::open(&path)?.optimize_history_index()?;
    println!("{}", report);
    Ok(())
}

pub(crate) fn clean(apply: bool) -> Result<()> {
    let path = db_path();
    anyhow::ensure!(path.is_file(), "History database was not found");
    let report = SqliteStore::open(&path)?.quarantine_history_noise(apply)?;
    println!("{}", serde_json::to_string(&report)?);
    Ok(())
}

fn load(reader: impl BufRead, store: &SqliteStore) -> Result<()> {
    let mut report = HistoryImport::default();
    let mut batch = Vec::new();
    let mut bytes = 0;
    let mut commit = |batch: &mut Vec<HistorySession>| -> Result<()> {
        if batch.is_empty() {
            return Ok(());
        }
        let result = store.import_history(batch)?;
        report.sessions += result.sessions;
        report.turns += result.turns;
        report.changed_memories += result.changed_memories;
        batch.clear();
        println!("{}", serde_json::to_string(&report)?);
        Ok(())
    };

    for (index, line) in reader.lines().enumerate() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        bytes += line.len();
        batch.push(
            serde_json::from_str::<HistorySession>(&line)
                .with_context(|| format!("invalid history input record {}", index + 1))?,
        );
        if batch.len() >= 8 || bytes >= 2 * 1024 * 1024 {
            commit(&mut batch)?;
            bytes = 0;
        }
    }
    commit(&mut batch)?;
    Ok(())
}
