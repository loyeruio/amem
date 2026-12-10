use super::{Api, Runtime};
use anyhow::Context;
use axum::extract::State;
use axum::http::StatusCode;
use axum::Json;
use serde::{Deserialize, Serialize};
use std::fs::{self, OpenOptions};
use std::io::ErrorKind;
use std::path::Path;
use ulid::Ulid;

pub(crate) const FOIL_FILE: &str = "personal-foil.json";
const DAILY_LIMIT: usize = 3;

#[derive(Default, Deserialize, Serialize)]
struct FoilStore {
    day: String,
    cards: Vec<String>,
}

#[derive(Serialize)]
pub(super) struct FoilSupply {
    cards: Vec<String>,
    limit: usize,
    remaining: usize,
    drawn: bool,
}

impl FoilStore {
    fn remaining(&self, today: &str) -> usize {
        if today > self.day.as_str() {
            DAILY_LIMIT
        } else {
            DAILY_LIMIT.saturating_sub(self.cards.len())
        }
    }

    fn draw(&mut self, today: &str) -> bool {
        if self.remaining(today) == 0 {
            return false;
        }
        if today > self.day.as_str() {
            self.cards.clear();
            self.day = today.to_owned();
        }

        let seed = hex::encode(rand::random::<[u8; 16]>());
        self.cards.push(seed);
        true
    }
}

fn load(root: &Path) -> anyhow::Result<FoilStore> {
    match fs::read(root.join(FOIL_FILE)) {
        Ok(bytes) => serde_json::from_slice(&bytes).context("Decode saved foil cards"),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(FoilStore::default()),
        Err(error) => Err(error).context("Read saved foil cards"),
    }
}

fn read_or_draw(root: &Path, draw: bool) -> anyhow::Result<FoilSupply> {
    let drawn;
    let store;
    let today;
    if draw {
        fs::create_dir_all(root)?;
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(root.join(".personal-foil.lock"))?;
        lock.lock()?;
        today = chrono::Local::now().format("%Y-%m-%d").to_string();
        let mut current = load(root)?;
        drawn = current.draw(&today);
        if drawn {
            let temporary = root.join(format!(".foil-{}.tmp", Ulid::new()));
            let result = (|| -> anyhow::Result<()> {
                let file = OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&temporary)?;
                serde_json::to_writer(&file, &current)?;
                file.sync_all()?;
                drop(file);
                fs::rename(&temporary, root.join(FOIL_FILE))?;
                Ok(())
            })();
            if result.is_err() {
                let _ = fs::remove_file(&temporary);
            }
            result?;
        }
        store = current;
    } else {
        today = chrono::Local::now().format("%Y-%m-%d").to_string();
        store = load(root)?;
        drawn = false;
    }
    Ok(FoilSupply {
        remaining: store.remaining(&today),
        cards: store.cards,
        limit: DAILY_LIMIT,
        drawn,
    })
}

async fn supply(draw: bool) -> Api<Json<FoilSupply>> {
    tokio::task::spawn_blocking(move || read_or_draw(&crate::config::data_dir(), draw))
        .await
        .map_err(anyhow::Error::from)
        .and_then(|result| result)
        .map(Json)
        .map_err(|error| {
            tracing::warn!(%error, "could not access saved foil cards");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                "Could not access saved foil cards",
            )
        })
}

pub(super) async fn read() -> Api<Json<FoilSupply>> {
    supply(false).await
}

pub(super) async fn draw_card(State(runtime): State<Runtime>) -> Api<Json<FoilSupply>> {
    let _edit = runtime.begin_edit().await?;
    supply(true).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn three_draws_then_new_local_day() {
        let mut store = FoilStore::default();
        for remaining in (0..DAILY_LIMIT).rev() {
            assert!(store.draw("2026-12-10"));
            assert_eq!(store.remaining("2026-12-10"), remaining);
        }
        assert!(!store.draw("2026-12-10"));
        assert!(!store.draw("2026-12-09"));
        assert_eq!(store.cards.len(), 3);
        assert_eq!(store.remaining("2026-12-11"), DAILY_LIMIT);
        assert!(store.draw("2026-12-11"));
        assert_eq!(store.remaining("2026-12-11"), 2);
        assert_eq!(store.cards.len(), 1);
    }
}
