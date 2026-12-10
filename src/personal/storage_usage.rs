use super::Api;
use axum::http::{header, StatusCode};
use axum::response::IntoResponse;
use axum::Json;
use serde::Serialize;
use std::fs;
use std::io::ErrorKind;
use std::path::Path;

#[derive(Default, Serialize)]
struct StorageUsage {
    bytes: u64,
    partial: bool,
}

fn measure(root: &Path) -> std::io::Result<StorageUsage> {
    let mut usage = StorageUsage::default();
    let mut directories = vec![root.to_path_buf()];
    while let Some(path) = directories.pop() {
        let entries = match fs::read_dir(&path) {
            Ok(entries) => entries,
            Err(error) if path == root => return Err(error),
            Err(error) if error.kind() == ErrorKind::NotFound => continue,
            Err(_) => {
                usage.partial = true;
                continue;
            }
        };
        for entry in entries {
            let metadata = entry.and_then(|entry| {
                let path = entry.path();
                fs::symlink_metadata(&path).map(|metadata| (path, metadata))
            });
            match metadata {
                Ok((path, metadata)) => {
                    if metadata.file_type().is_symlink() {
                        continue;
                    }
                    #[cfg(windows)]
                    {
                        use std::os::windows::fs::MetadataExt;
                        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
                        if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
                            continue;
                        }
                    }
                    if metadata.is_file() {
                        usage.bytes = usage.bytes.saturating_add(metadata.len());
                    } else if metadata.is_dir() {
                        directories.push(path);
                    }
                }
                Err(error) if error.kind() == ErrorKind::NotFound => (),
                Err(_) => usage.partial = true,
            }
        }
    }
    Ok(usage)
}

pub(super) async fn read() -> Api<impl IntoResponse> {
    let result = tokio::task::spawn_blocking(|| measure(&crate::config::data_dir())).await;
    if let Ok(Ok(usage)) = result {
        return Ok(([(header::CACHE_CONTROL, "no-store")], Json(usage)));
    }
    Err((
        StatusCode::INTERNAL_SERVER_ERROR,
        "Could not read library size",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn includes_nested_library_files_and_excludes_symlinks() {
        let root = std::env::temp_dir().join(format!("amem-storage-{}", ulid::Ulid::new()));
        fs::create_dir(&root).unwrap();
        fs::create_dir(root.join("wiki")).unwrap();
        fs::write(root.join("memory.db"), [0; 123]).unwrap();
        fs::write(root.join("memory.db-wal"), [0; 21]).unwrap();
        fs::write(root.join("wiki/notes.md"), [0; 56]).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&root, root.join("outside")).unwrap();
        let usage = measure(&root);
        fs::remove_dir_all(root).unwrap();
        let usage = usage.unwrap();
        assert_eq!(usage.bytes, 200);
        assert!(!usage.partial);
    }
}
