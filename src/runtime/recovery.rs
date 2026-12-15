use crate::error::LaunchError;
use crate::integrity::is_valid;
use std::path::{Path, PathBuf};
use tokio::fs;

fn staging_path(version_path: &Path) -> PathBuf {
    let mut p = version_path.to_path_buf();
    let name = format!(
        "{}.staging",
        p.file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    );
    p.set_file_name(name);
    p
}

fn backup_path(version_path: &Path) -> PathBuf {
    let mut p = version_path.to_path_buf();
    let name = format!(
        "{}.backup",
        p.file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    );
    p.set_file_name(name);
    p
}

pub struct StagedInstall {
    pub dir: PathBuf,

    final_dir: PathBuf,
    committed: bool,
}

impl StagedInstall {
    pub async fn new(version_path: PathBuf) -> Result<Self, LaunchError> {
        let stage = staging_path(&version_path);

        if stage.exists() {
            fs::remove_dir_all(&stage)
                .await
                .map_err(|e| LaunchError::fs("remove_dir_all", stage.clone(), e))?;
        }

        fs::create_dir_all(&stage)
            .await
            .map_err(|e| LaunchError::fs("create_dir_all", stage.clone(), e))?;

        Ok(Self {
            dir: stage,
            final_dir: version_path,
            committed: false,
        })
    }

    pub async fn commit(mut self) -> Result<(), LaunchError> {
        let backup = backup_path(&self.final_dir);

        if self.final_dir.exists() {
            if backup.exists() {
                let _ = fs::remove_dir_all(&backup).await;
            }
            fs::rename(&self.final_dir, &backup)
                .await
                .map_err(|e| LaunchError::fs("rename", self.final_dir.clone(), e))?;
        }

        match fs::rename(&self.dir, &self.final_dir).await {
            Ok(()) => {
                if backup.exists() {
                    let _ = fs::remove_dir_all(&backup).await;
                }
                self.committed = true;
                Ok(())
            }
            Err(rename_err) => {
                if backup.exists() {
                    match fs::rename(&backup, &self.final_dir).await {
                        Ok(()) => {
                            return Err(LaunchError::SwapFailed {
                                version: self
                                    .final_dir
                                    .file_name()
                                    .map(|n| n.to_string_lossy().into_owned())
                                    .unwrap_or_default(),
                                rollback_status: "succeeded",
                            });
                        }
                        Err(_) => {
                            return Err(LaunchError::SwapFailed {
                                version: self
                                    .final_dir
                                    .file_name()
                                    .map(|n| n.to_string_lossy().into_owned())
                                    .unwrap_or_default(),
                                rollback_status: "failed",
                            });
                        }
                    }
                }

                Err(LaunchError::fs(
                    "rename (commit)",
                    self.final_dir.clone(),
                    rename_err,
                ))
            }
        }
    }
}

impl Drop for StagedInstall {
    fn drop(&mut self) {
        if !self.committed && self.dir.exists() {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }
}

pub async fn cleanup_stale_staging(versions_dir: &Path) -> Result<usize, LaunchError> {
    let mut count = 0;
    let mut entries = match fs::read_dir(versions_dir).await {
        Ok(e) => e,
        Err(_) => return Ok(0),
    };

    while let Some(entry) = entries
        .next_entry()
        .await
        .map_err(|e| LaunchError::fs("read_dir", versions_dir.to_path_buf(), e))?
    {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.ends_with(".staging") || name.ends_with(".backup") {
            if entry.file_type().await.map(|t| t.is_dir()).unwrap_or(false) {
                fs::remove_dir_all(entry.path())
                    .await
                    .map_err(|e| LaunchError::fs("remove_dir_all", entry.path(), e))?;
                count += 1;
            }
        }
    }

    Ok(count)
}

pub async fn verify_restore_integrity(
    files: &[(PathBuf, Option<String>)],
) -> Result<(), LaunchError> {
    for (path, expected_sha1) in files {
        if !is_valid(path, expected_sha1.as_deref(), None).await {
            return Err(LaunchError::Sha1Mismatch {
                path: path.clone(),
                expected: expected_sha1.clone().unwrap_or_else(|| "<none>".into()),
                actual: "<failed check>".into(),
            });
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[tokio::test]
    async fn staging_path_has_suffix() {
        let p = PathBuf::from("/tmp/versions/1.20.4");
        assert!(staging_path(&p).to_string_lossy().ends_with(".staging"));
    }

    #[tokio::test]
    async fn backup_path_has_suffix() {
        let p = PathBuf::from("/tmp/versions/1.20.4");
        assert!(backup_path(&p).to_string_lossy().ends_with(".backup"));
    }

    #[tokio::test]
    async fn staged_install_creates_dir() {
        let dir = tempdir().unwrap();
        let final_path = dir.path().join("1.20.4");
        let staged = StagedInstall::new(final_path.clone()).await.unwrap();
        assert!(staged.dir.exists());
    }

    #[tokio::test]
    async fn staged_install_drop_cleans_up() {
        let dir = tempdir().unwrap();
        let final_path = dir.path().join("1.20.4");
        let stage_path = {
            let staged = StagedInstall::new(final_path.clone()).await.unwrap();
            staged.dir.clone()
        };
        assert!(
            !stage_path.exists(),
            "staging dir should be cleaned up on drop"
        );
    }

    #[tokio::test]
    async fn staged_install_commit_moves_dir() {
        let dir = tempdir().unwrap();
        let final_path = dir.path().join("1.20.4");
        let staged = StagedInstall::new(final_path.clone()).await.unwrap();

        tokio::fs::write(staged.dir.join("test.txt"), b"hello")
            .await
            .unwrap();

        staged.commit().await.unwrap();

        assert!(final_path.exists());
        assert!(final_path.join("test.txt").exists());
    }

    #[tokio::test]
    async fn staged_install_commit_backs_up_existing() {
        let dir = tempdir().unwrap();
        let final_path = dir.path().join("1.20.4");

        tokio::fs::create_dir_all(&final_path).await.unwrap();
        tokio::fs::write(final_path.join("old.txt"), b"old")
            .await
            .unwrap();

        let staged = StagedInstall::new(final_path.clone()).await.unwrap();
        tokio::fs::write(staged.dir.join("new.txt"), b"new")
            .await
            .unwrap();
        staged.commit().await.unwrap();

        assert!(final_path.join("new.txt").exists());

        assert!(!final_path.join("old.txt").exists());
    }

    #[tokio::test]
    async fn cleanup_stale_staging_removes_dirs() {
        let dir = tempdir().unwrap();
        let versions = dir.path().join("versions");
        tokio::fs::create_dir_all(&versions).await.unwrap();

        let stale = versions.join("1.20.4.staging");
        tokio::fs::create_dir_all(&stale).await.unwrap();

        let count = cleanup_stale_staging(&versions).await.unwrap();
        assert_eq!(count, 1);
        assert!(!stale.exists());
    }

    #[tokio::test]
    async fn cleanup_stale_staging_nonexistent_versions_dir() {
        let dir = tempdir().unwrap();
        let versions = dir.path().join("nonexistent");
        let count = cleanup_stale_staging(&versions).await.unwrap();
        assert_eq!(count, 0);
    }
}
