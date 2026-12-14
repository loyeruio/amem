//! Short-lived decoded dialogue for consecutive reads. Callers resolve
//! local access and verify the thread lineage independently on every read.
use super::{Stamp, REUSE};
use crate::collector::adapters::{self, TranscriptTurn};
use std::{collections::VecDeque, io, path::Path, sync::Mutex, time::Instant};

struct Page {
    stamp: Stamp,
    end: Option<u64>,
    saved: Instant,
    bytes: usize,
    last_event: bool,
    turns: Vec<TranscriptTurn>,
}

const MAX_BYTES: usize = 6 * 1024 * 1024;
static PAGES: Mutex<VecDeque<Page>> = Mutex::new(VecDeque::new());

pub(crate) fn read_codex_transcript(
    path: &Path,
    id: &str,
    end: Option<u64>,
) -> io::Result<Vec<TranscriptTurn>> {
    let (Some(stamp), Ok(runtime)) = (Stamp::read(path, id), tokio::runtime::Handle::try_current())
    else {
        return adapters::read_codex_transcript(path, id, end);
    };
    let previous = PAGES.lock().ok().and_then(|pages| {
        pages
            .iter()
            .find(|p| {
                p.stamp.path == stamp.path
                    && p.stamp.session == stamp.session
                    && p.end == end
                    && p.saved.elapsed() < REUSE
            })
            .map(|p| (p.stamp.clone(), p.turns.clone(), p.last_event, p.saved))
    });
    let mut last_event = false;
    let mut saved = Instant::now();
    let mut offset = 0;
    let mut prefix = Vec::new();
    if let Some((old, turns, event, start)) = previous {
        if old == stamp {
            return Ok(turns);
        }
        if end.is_none() && stamp.follows(&old) {
            offset = old.size;
            last_event = event;
            saved = start;
            prefix = turns;
        }
    }
    // Do not hold the cache lock while opening, decompressing or parsing.
    let turns = if end.is_none() && path.extension().is_some_and(|e| e == "jsonl") {
        adapters::resume_codex(path, id, offset, prefix, &mut last_event, None)?.0
    } else {
        adapters::read_codex_transcript(path, id, end)?
    };
    let bytes = turns.len() * std::mem::size_of::<TranscriptTurn>()
        + turns
            .iter()
            .map(|t| t.text.len() + t.role.len())
            .sum::<usize>();
    if bytes <= MAX_BYTES && Stamp::read(path, id).as_ref() == Some(&stamp) {
        if let Ok(mut pages) = PAGES.lock() {
            pages.retain(|p| {
                p.saved.elapsed() < REUSE && (p.stamp.path != stamp.path || p.end != end)
            });
            while pages.len() >= 4
                || pages.iter().map(|p| p.bytes).sum::<usize>() + bytes > MAX_BYTES
            {
                pages.pop_front();
            }
            let expires = REUSE.saturating_sub(saved.elapsed());
            pages.push_back(Page {
                stamp,
                last_event,
                end,
                saved,
                bytes,
                turns: turns.clone(),
            });
            runtime.spawn(async move {
                tokio::time::sleep(expires).await;
                if let Ok(mut pages) = PAGES.lock() {
                    pages.retain(|p| p.saved != saved);
                }
            });
        }
    }
    Ok(turns)
}
