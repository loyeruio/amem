use super::extractor::Window;
use crate::config::sha256_hex;
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use ulid::Ulid;

pub(crate) const READY_LIMIT: usize = 4000;

#[derive(Serialize, Deserialize)]
pub(crate) struct Entry {
    pub source: String,
    pub window: Window,
}

#[derive(Clone)]
pub(crate) struct Queue {
    pending: PathBuf,
    ready: PathBuf,
}

impl Queue {
    pub fn open(root: &Path) -> Result<Self> {
        let queue = Self {
            pending: root.join("pending"),
            ready: root.join("ready"),
        };
        for dir in [&queue.pending, &queue.ready] {
            let mut builder = fs::DirBuilder::new();
            builder.recursive(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                builder.mode(0o700);
            }
            builder.create(dir)?;
        }
        Ok(queue)
    }

    pub fn save(&self, source: &str, window: &Window) -> Result<()> {
        let path = self.pending_path(source);
        let temporary = path.with_extension("tmp");
        let mut options = OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&temporary)?;
        serde_json::to_writer(
            &mut file,
            &Entry {
                source: source.to_owned(),
                window: window.clone(),
            },
        )?;
        file.flush()?;
        file.sync_all()?;
        drop(file);
        fs::rename(temporary, path)?;
        sync_directory(&self.pending)?;
        Ok(())
    }

    pub fn seal(&self, source: &str) -> Result<()> {
        fs::rename(
            self.pending_path(source),
            self.ready
                .join(format!("{}-{}.json", Ulid::new(), sha256_hex(source))),
        )?;
        sync_directory(&self.ready)?;
        sync_directory(&self.pending)?;
        Ok(())
    }

    fn pending_path(&self, source: &str) -> PathBuf {
        self.pending.join(format!("{}.json", sha256_hex(source)))
    }

    pub fn pending_files(&self) -> Result<Vec<PathBuf>> {
        queue_files(&self.pending)
    }

    pub fn ready_files(&self) -> Result<Vec<PathBuf>> {
        queue_files(&self.ready)
    }
}

pub(crate) fn read_entry(path: &Path) -> Result<Entry> {
    Ok(serde_json::from_slice(&fs::read(path)?)?)
}

pub(crate) fn depth(root: &Path) -> Result<usize> {
    if !root.exists() {
        return Ok(0);
    }
    Ok(queue_files(&root.join("pending"))?.len() + queue_files(&root.join("ready"))?.len())
}

fn queue_files(dir: &Path) -> Result<Vec<PathBuf>> {
    let mut paths = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        if entry.file_type()?.is_file() && entry.path().extension().is_some_and(|ext| ext == "json")
        {
            paths.push(entry.path());
        }
    }
    paths.sort_unstable();
    Ok(paths)
}

fn sync_directory(dir: &Path) -> Result<()> {
    #[cfg(unix)]
    fs::File::open(dir)?.sync_all()?;
    #[cfg(not(unix))]
    let _ = dir;
    Ok(())
}
