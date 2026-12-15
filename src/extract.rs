use crate::error::LaunchError;
use std::path::{Component, Path, PathBuf};
use tokio::fs;
use tokio_util::compat::TokioAsyncWriteCompatExt;

#[derive(Debug, Clone)]
pub struct ExtractionConfig {
    pub max_files: usize,

    pub max_total_size: u64,

    pub max_single_file_size: u64,
}

impl Default for ExtractionConfig {
    fn default() -> Self {
        Self {
            max_files: 10_000,
            max_total_size: 2 * 1024 * 1024 * 1024,
            max_single_file_size: 512 * 1024 * 1024,
        }
    }
}

fn safe_entry_path(
    entry_name: &str,
    target_dir: &Path,
    zip_path: &Path,
) -> Result<PathBuf, LaunchError> {
    if entry_name.contains('\0') {
        return Err(LaunchError::UnsafePath {
            zip: zip_path.to_path_buf(),
            entry: entry_name.to_string(),
            reason: "null byte in entry name",
        });
    }

    let candidate = target_dir.join(entry_name);

    for component in Path::new(entry_name).components() {
        match component {
            Component::Normal(_) | Component::CurDir => {}
            Component::RootDir | Component::Prefix(_) => {
                return Err(LaunchError::UnsafePath {
                    zip: zip_path.to_path_buf(),
                    entry: entry_name.to_string(),
                    reason: "absolute path in entry name",
                });
            }
            Component::ParentDir => {
                return Err(LaunchError::PathTraversal {
                    zip: zip_path.to_path_buf(),
                    entry: entry_name.to_string(),
                });
            }
        }
    }

    let target_str = target_dir.to_string_lossy();
    let candidate_str = candidate.to_string_lossy();
    if !candidate_str.starts_with(target_str.as_ref()) {
        return Err(LaunchError::PathTraversal {
            zip: zip_path.to_path_buf(),
            entry: entry_name.to_string(),
        });
    }

    Ok(candidate)
}

pub async fn extract_file(
    zip_path: &Path,
    entry_name: &str,
    dest_path: &Path,
    config: &ExtractionConfig,
) -> Result<(), LaunchError> {
    if dest_path.exists() {
        return Ok(());
    }

    validate_entry_name(entry_name, zip_path)?;

    let archive = async_zip::tokio::read::fs::ZipFileReader::new(zip_path)
        .await
        .map_err(|e| LaunchError::Zip {
            path: zip_path.to_path_buf(),
            source: Box::new(e),
        })?;

    let entries = archive.file().entries();

    for i in 0..entries.len() {
        let entry = entries.get(i).ok_or_else(|| LaunchError::Zip {
            path: zip_path.to_path_buf(),
            source: "entry index out of range".into(),
        })?;

        let name = entry.filename().as_str().map_err(|e| LaunchError::Zip {
            path: zip_path.to_path_buf(),
            source: Box::new(e),
        })?;

        if name != entry_name {
            continue;
        }

        let is_dir = entry.dir().map_err(|e| LaunchError::Zip {
            path: zip_path.to_path_buf(),
            source: Box::new(e),
        })?;

        if is_dir {
            fs::create_dir_all(dest_path)
                .await
                .map_err(|e| LaunchError::fs("create_dir_all", dest_path, e))?;
            return Ok(());
        }

        let uncompressed = entry.uncompressed_size();
        if uncompressed > config.max_single_file_size {
            return Err(LaunchError::ExtractionLimitExceeded {
                zip: zip_path.to_path_buf(),
                reason: format!(
                    "entry '{entry_name}' uncompressed size {uncompressed} exceeds limit {}",
                    config.max_single_file_size
                ),
            });
        }

        if let Some(parent) = dest_path.parent() {
            if !parent.exists() {
                fs::create_dir_all(parent)
                    .await
                    .map_err(|e| LaunchError::fs("create_dir_all", parent, e))?;
            }
        }

        let mut reader = archive
            .reader_without_entry(i)
            .await
            .map_err(|e| LaunchError::Zip {
                path: zip_path.to_path_buf(),
                source: Box::new(e),
            })?;

        let writer = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(dest_path)
            .await
            .map_err(|e| LaunchError::fs("create_new", dest_path, e))?;

        futures_lite::io::copy(&mut reader, &mut writer.compat_write())
            .await
            .map_err(|e| LaunchError::Zip {
                path: zip_path.to_path_buf(),
                source: Box::new(e),
            })?;

        return Ok(());
    }

    Ok(())
}

pub async fn extract_all(
    zip_path: &Path,
    extract_dir: &Path,
    config: &ExtractionConfig,
) -> Result<Vec<(String, PathBuf)>, LaunchError> {
    let archive = async_zip::tokio::read::fs::ZipFileReader::new(zip_path)
        .await
        .map_err(|e| LaunchError::Zip {
            path: zip_path.to_path_buf(),
            source: Box::new(e),
        })?;

    let total_entries = archive.file().entries().len();
    if total_entries > config.max_files {
        return Err(LaunchError::ExtractionLimitExceeded {
            zip: zip_path.to_path_buf(),
            reason: format!(
                "{total_entries} entries exceeds max_files limit of {}",
                config.max_files
            ),
        });
    }

    let mut extracted = Vec::new();
    let mut total_size: u64 = 0;

    for i in 0..total_entries {
        let entry = archive
            .file()
            .entries()
            .get(i)
            .ok_or_else(|| LaunchError::Zip {
                path: zip_path.to_path_buf(),
                source: "entry index out of range".into(),
            })?;

        let raw_name = entry.filename().as_str().map_err(|e| LaunchError::Zip {
            path: zip_path.to_path_buf(),
            source: Box::new(e),
        })?;

        if should_skip_entry(raw_name) {
            continue;
        }

        let dest = safe_entry_path(raw_name, extract_dir, zip_path)?;

        let is_dir = entry.dir().map_err(|e| LaunchError::Zip {
            path: zip_path.to_path_buf(),
            source: Box::new(e),
        })?;

        if is_dir {
            fs::create_dir_all(&dest)
                .await
                .map_err(|e| LaunchError::fs("create_dir_all", &dest, e))?;
            continue;
        }

        let uncompressed = entry.uncompressed_size();
        if uncompressed > config.max_single_file_size {
            return Err(LaunchError::ExtractionLimitExceeded {
                zip: zip_path.to_path_buf(),
                reason: format!(
                    "entry '{raw_name}' uncompressed size {uncompressed} exceeds single-file limit {}",
                    config.max_single_file_size
                ),
            });
        }
        total_size = total_size.saturating_add(uncompressed);
        if total_size > config.max_total_size {
            return Err(LaunchError::ExtractionLimitExceeded {
                zip: zip_path.to_path_buf(),
                reason: format!(
                    "total extracted size would exceed limit of {} bytes",
                    config.max_total_size
                ),
            });
        }

        if dest.exists() {
            extracted.push((raw_name.to_string(), dest));
            continue;
        }

        if let Some(parent) = dest.parent() {
            if !parent.exists() {
                fs::create_dir_all(parent)
                    .await
                    .map_err(|e| LaunchError::fs("create_dir_all", parent, e))?;
            }
        }

        let mut reader = archive
            .reader_without_entry(i)
            .await
            .map_err(|e| LaunchError::Zip {
                path: zip_path.to_path_buf(),
                source: Box::new(e),
            })?;

        let writer = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&dest)
            .await
            .map_err(|e| LaunchError::fs("create_new", &dest, e))?;

        futures_lite::io::copy(&mut reader, &mut writer.compat_write())
            .await
            .map_err(|e| LaunchError::Zip {
                path: zip_path.to_path_buf(),
                source: Box::new(e),
            })?;

        extracted.push((raw_name.to_string(), dest));
    }

    Ok(extracted)
}

fn should_skip_entry(name: &str) -> bool {
    name.ends_with(".git")
        || name.ends_with(".sha1")
        || name.starts_with("META-INF/")
        || name.starts_with("META-INF\\")
}

fn validate_entry_name(name: &str, zip_path: &Path) -> Result<(), LaunchError> {
    for component in Path::new(name).components() {
        match component {
            Component::Normal(_) | Component::CurDir => {}
            Component::ParentDir => {
                return Err(LaunchError::PathTraversal {
                    zip: zip_path.to_path_buf(),
                    entry: name.to_string(),
                });
            }
            Component::RootDir | Component::Prefix(_) => {
                return Err(LaunchError::UnsafePath {
                    zip: zip_path.to_path_buf(),
                    entry: name.to_string(),
                    reason: "absolute path in entry name",
                });
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    async fn write_test_zip(path: &Path, entries: &[(&str, &[u8])]) {
        use async_zip::tokio::write::ZipFileWriter;
        use async_zip::{Compression, ZipEntryBuilder};

        let file = tokio::fs::File::create(path).await.unwrap();
        let mut writer = ZipFileWriter::with_tokio(file);

        for (name, data) in entries {
            let entry =
                ZipEntryBuilder::new(async_zip::ZipString::from(*name), Compression::Stored);
            writer.write_entry_whole(entry, data).await.unwrap();
        }

        writer.close().await.unwrap();
    }

    #[test]
    fn safe_entry_path_normal() {
        let target = Path::new("/tmp/extract");
        let result = safe_entry_path("foo/bar.txt", target, Path::new("test.zip"));
        assert!(result.is_ok());
        assert_eq!(result.unwrap(), PathBuf::from("/tmp/extract/foo/bar.txt"));
    }

    #[test]
    fn safe_entry_path_traversal() {
        let target = Path::new("/tmp/extract");
        let result = safe_entry_path("../etc/passwd", target, Path::new("evil.zip"));
        assert!(matches!(result, Err(LaunchError::PathTraversal { .. })));
    }

    #[test]
    fn safe_entry_path_absolute() {
        let target = Path::new("/tmp/extract");
        let result = safe_entry_path("/etc/passwd", target, Path::new("evil.zip"));
        assert!(matches!(result, Err(LaunchError::UnsafePath { .. })));
    }

    #[test]
    fn skip_entry_meta_inf() {
        assert!(should_skip_entry("META-INF/MANIFEST.MF"));
        assert!(should_skip_entry("META-INF/"));
    }

    #[test]
    fn skip_entry_sha1() {
        assert!(should_skip_entry("file.sha1"));
    }

    #[test]
    fn skip_entry_normal_file() {
        assert!(!should_skip_entry("lwjgl.dll"));
        assert!(!should_skip_entry("natives/linux/libawt.so"));
    }

    #[tokio::test]
    async fn extract_all_basic() {
        let dir = tempdir().unwrap();
        let zip = dir.path().join("test.zip");

        write_test_zip(
            &zip,
            &[("hello.txt", b"hello world"), ("sub/world.txt", b"world")],
        )
        .await;

        let out = dir.path().join("out");
        let config = ExtractionConfig::default();
        let extracted = extract_all(&zip, &out, &config).await.unwrap();

        assert_eq!(extracted.len(), 2);
        assert!(out.join("hello.txt").exists());
        assert!(out.join("sub/world.txt").exists());
        let content = tokio::fs::read_to_string(out.join("hello.txt"))
            .await
            .unwrap();
        assert_eq!(content, "hello world");
    }

    #[tokio::test]
    async fn extract_all_skips_meta_inf() {
        let dir = tempdir().unwrap();
        let zip = dir.path().join("test.zip");

        write_test_zip(
            &zip,
            &[
                ("META-INF/MANIFEST.MF", b"Manifest-Version: 1.0"),
                ("lwjgl.dll", b"\x00\x01\x02"),
            ],
        )
        .await;

        let out = dir.path().join("out");
        let extracted = extract_all(&zip, &out, &ExtractionConfig::default())
            .await
            .unwrap();

        assert_eq!(extracted.len(), 1);
        assert!(out.join("lwjgl.dll").exists());
        assert!(!out.join("META-INF").exists());
    }

    #[tokio::test]
    async fn extract_all_idempotent() {
        let dir = tempdir().unwrap();
        let zip = dir.path().join("test.zip");
        write_test_zip(&zip, &[("file.txt", b"data")]).await;

        let out = dir.path().join("out");
        let config = ExtractionConfig::default();

        extract_all(&zip, &out, &config).await.unwrap();

        let r2 = extract_all(&zip, &out, &config).await;
        assert!(r2.is_ok());
    }

    #[tokio::test]
    async fn extract_all_max_files_exceeded() {
        let dir = tempdir().unwrap();
        let zip = dir.path().join("many.zip");

        write_test_zip(
            &zip,
            &[
                ("a.txt", b"1"),
                ("b.txt", b"2"),
                ("c.txt", b"3"),
                ("d.txt", b"4"),
                ("e.txt", b"5"),
            ],
        )
        .await;

        let config = ExtractionConfig {
            max_files: 3,
            ..Default::default()
        };
        let out = dir.path().join("out");
        let result = extract_all(&zip, &out, &config).await;
        assert!(matches!(
            result,
            Err(LaunchError::ExtractionLimitExceeded { .. })
        ));
    }

    #[tokio::test]
    async fn extract_file_basic() {
        let dir = tempdir().unwrap();
        let zip = dir.path().join("test.zip");
        write_test_zip(&zip, &[("readme.txt", b"hello")]).await;

        let dest = dir.path().join("readme.txt");
        let config = ExtractionConfig::default();
        extract_file(&zip, "readme.txt", &dest, &config)
            .await
            .unwrap();

        let content = tokio::fs::read_to_string(&dest).await.unwrap();
        assert_eq!(content, "hello");
    }

    #[tokio::test]
    async fn extract_file_idempotent() {
        let dir = tempdir().unwrap();
        let zip = dir.path().join("test.zip");
        write_test_zip(&zip, &[("readme.txt", b"hello")]).await;

        let dest = dir.path().join("readme.txt");
        let config = ExtractionConfig::default();
        extract_file(&zip, "readme.txt", &dest, &config)
            .await
            .unwrap();

        extract_file(&zip, "readme.txt", &dest, &config)
            .await
            .unwrap();
    }
}
