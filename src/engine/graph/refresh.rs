//! One publication order per resident graph. SQLite owns the records. A write
//! invalidates after commit, and readers pay for at most one build per revision.
use super::NeuronGraph;
use crate::config::EmbeddingIndex;
use crate::storage::sqlite::SqliteStore;
use anyhow::Result;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};

#[derive(Default, Debug)]
struct Clock {
    requested: AtomicU64,
    publisher: Mutex<()>,
}

#[derive(Default, Debug)]
pub(super) struct Revision {
    clock: Arc<Clock>,
    published: u64,
}

type Resident = Arc<RwLock<NeuronGraph>>;

pub(crate) fn invalidate(graph: &Resident) {
    graph
        .read()
        .expect("graph read lock poisoned")
        .revision
        .clock
        .requested
        .fetch_add(1, Ordering::Release);
}

fn pending(graph: &Resident) -> Option<(Arc<Clock>, u64)> {
    let current = graph.read().expect("graph read lock poisoned");
    let revision = &current.revision;
    let requested = revision.clock.requested.load(Ordering::Acquire);
    (requested != revision.published).then(|| (revision.clock.clone(), requested))
}

fn publish(graph: &Resident, build: impl FnOnce() -> Result<NeuronGraph>) -> Result<()> {
    let Some((clock, _)) = pending(graph) else {
        return Ok(());
    };
    let _writer = clock.publisher.lock().expect("graph publisher poisoned");
    // Another reader may have published while we waited. Capture the revision
    // BEFORE loading SQLite so a concurrent commit cannot be marked as seen.
    let Some((_, target)) = pending(graph) else {
        return Ok(());
    };
    let mut next = build()?;
    next.revision = Revision {
        clock: clock.clone(),
        published: target,
    };
    // Neither SQLite I/O, graph construction nor dropping the old allocations
    // happens while readers are excluded.
    let old = std::mem::replace(
        &mut *graph.write().expect("graph write lock poisoned"),
        next,
    );
    drop(_writer);
    drop(old);
    Ok(())
}

pub(crate) fn ensure(graph: &Resident, store: &SqliteStore, index: &EmbeddingIndex) -> Result<()> {
    publish(graph, || {
        store
            .load_graph_snapshot(index)
            .map(NeuronGraph::from_snapshot)
    })
}

pub(crate) async fn ensure_async(
    graph: &Resident,
    store: &SqliteStore,
    index: &EmbeddingIndex,
) -> Result<()> {
    if pending(graph).is_none() {
        return Ok(());
    }
    let (graph, store, index) = (graph.clone(), store.clone(), index.clone());
    tokio::task::spawn_blocking(move || ensure(&graph, &store, &index)).await?
}

// Serialize vector patches with full publications. A snapshot already under
// construction could otherwise replace newer vectors and synonym links.
pub(crate) fn patch_vectors(
    graph: &Resident,
    store: &SqliteStore,
    index: &EmbeddingIndex,
    changed: Vec<(String, Vec<f32>)>,
) -> Result<()> {
    let clock = graph
        .read()
        .expect("graph read lock poisoned")
        .revision
        .clock
        .clone();
    {
        let _writer = clock.publisher.lock().expect("graph publisher poisoned");
        let links = store.load_cue_synapses()?;
        let mut current = graph.write().expect("graph write lock poisoned");
        if changed
            .iter()
            .all(|(id, _)| current.cue_id_to_idx.contains_key(id))
        {
            current.refresh_cue_vectors(changed, links);
            return Ok(());
        }
    }
    invalidate(graph);
    ensure(graph, store, index)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Barrier;
    use std::thread;

    #[test]
    fn failed_build_remains_pending_and_bursts_coalesce() {
        let graph = Resident::default();
        for _ in 0..100 {
            invalidate(&graph);
        }
        assert!(publish(&graph, || anyhow::bail!("fixture load failure")).is_err());
        assert!(pending(&graph).is_some());
        let builds = AtomicU64::new(0);
        thread::scope(|scope| {
            for _ in 0..12 {
                scope.spawn(|| {
                    publish(&graph, || {
                        builds.fetch_add(1, Ordering::Relaxed);
                        Ok(NeuronGraph::default())
                    })
                    .unwrap();
                });
            }
        });
        assert_eq!(builds.load(Ordering::Relaxed), 1);
        assert_eq!(graph.read().unwrap().revision.published, 100);
        assert!(pending(&graph).is_none());
    }

    #[test]
    fn a_commit_during_construction_requires_a_new_publication() {
        let graph = Resident::default();
        invalidate(&graph);
        let barrier = Barrier::new(2);
        thread::scope(|scope| {
            let first = scope.spawn(|| {
                publish(&graph, || {
                    barrier.wait();
                    barrier.wait();
                    Ok(NeuronGraph::default())
                })
                .unwrap();
            });
            barrier.wait();
            invalidate(&graph);
            let second = scope.spawn(|| {
                publish(&graph, || {
                    let mut next = NeuronGraph::default();
                    next.cue_ids.push("later".to_string());
                    Ok(next)
                })
                .unwrap();
            });
            barrier.wait();
            first.join().unwrap();
            second.join().unwrap();
        });
        let visible = graph.read().unwrap();
        assert_eq!(visible.revision.published, 2);
        assert_eq!(visible.cue_ids, ["later"]);
    }
}
