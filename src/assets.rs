use crate::Launcher;
use crate::download::{DownloadConfig, DownloadManager, DownloadTask};
use crate::error::LaunchError;
use crate::events::LauncherEvent;
use crate::integrity::{is_valid, sha1_of_file};
use crate::mojang::AssetIndexFile;
use std::collections::HashMap;
use std::sync::Arc;
use tokio::fs;
use tokio_util::sync::CancellationToken;

const CONCURRENT_DOWNLOADS: usize = 32;

impl Launcher {
    pub async fn install_assets(&mut self, cancel: CancellationToken) -> Result<(), LaunchError> {
        let profile = self
            .version
            .profile
            .as_ref()
            .ok_or_else(|| LaunchError::InstallFailed {
                version: self.version.id.clone(),
                phase: "install_assets",
                reason: "version must be installed before installing assets".into(),
            })?;

        let asset_index_id = profile.asset_index_name().to_string();
        let asset_index_url = profile
            .asset_index
            .as_ref()
            .map(|ai| ai.url.clone())
            .ok_or_else(|| {
                LaunchError::missing_field(
                    "assetIndex.url",
                    format!("version metadata for {}", self.version.id),
                )
            })?;
        let asset_index_sha1 = profile.asset_index.as_ref().and_then(|ai| ai.sha1.clone());

        let assets_dir = self.game_dir.join("assets");
        let indexes_dir = assets_dir.join("indexes");
        let objects_dir = assets_dir.join("objects");

        fs::create_dir_all(&indexes_dir)
            .await
            .map_err(|e| LaunchError::fs("create_dir_all", indexes_dir.clone(), e))?;
        fs::create_dir_all(&objects_dir)
            .await
            .map_err(|e| LaunchError::fs("create_dir_all", objects_dir.clone(), e))?;

        self.apply_log4j_fix(cancel.clone()).await?;

        let index_path = indexes_dir.join(format!("{asset_index_id}.json"));
        if !is_valid(&index_path, asset_index_sha1.as_deref(), None).await {
            let mgr = DownloadManager::new(DownloadConfig::default())
                .map_err(|e| LaunchError::Other(e.to_string()))?;
            let mut task = DownloadTask::new(asset_index_url, index_path.clone());
            if let Some(ref sha1) = asset_index_sha1 {
                task = task.with_sha1(sha1.clone());
            }
            mgr.download_one(task, cancel.clone(), Arc::new(|_| {}))
                .await?;
        }

        let raw = fs::read_to_string(&index_path)
            .await
            .map_err(|e| LaunchError::fs("read", index_path.clone(), e))?;
        let index: AssetIndexFile = serde_json::from_str(&raw)
            .map_err(|e| LaunchError::json(format!("asset index {asset_index_id}"), e))?;

        let known_hashes: std::collections::HashSet<&str> =
            index.objects.values().map(|o| o.hash.as_str()).collect();

        prune_objects_dir(&objects_dir, &known_hashes).await?;

        let is_legacy =
            index.map_to_resources || asset_index_id == "legacy" || asset_index_id == "pre-1.6";
        let resources_dir = self.game_dir.join("resources");

        let mut tasks: Vec<DownloadTask> = Vec::new();
        let mut total_bytes: u64 = 0;

        for (name, obj) in &index.objects {
            let object_path = objects_dir.join(obj.hash_prefix()).join(&obj.hash);
            if !is_valid(&object_path, Some(&obj.hash), Some(obj.size)).await {
                total_bytes += obj.size;
                tasks.push(
                    DownloadTask::new(obj.cdn_url(), object_path.clone())
                        .with_sha1(obj.hash.clone())
                        .with_size(obj.size),
                );
            }

            if is_legacy {
                let resource_path = resources_dir.join(name);
                if !resource_path.exists() {}
            }
        }

        if !tasks.is_empty() {
            self.emit_event(LauncherEvent::InstallationProgress {
                version: self.version.id.clone(),
                phase: "downloading_assets".into(),
                current: 0,
                total: total_bytes,
                item: String::new(),
            });

            let event_bus = self.event_bus.clone();
            let version_id = self.version.id.clone();
            let downloaded_bytes = Arc::new(std::sync::atomic::AtomicU64::new(0));
            let db = Arc::clone(&downloaded_bytes);

            let mgr = DownloadManager::new(DownloadConfig {
                max_concurrent: CONCURRENT_DOWNLOADS,
                ..Default::default()
            })
            .map_err(|e| LaunchError::Other(e.to_string()))?;

            mgr.download_all(tasks, cancel.clone(), move |progress| {
                let prev = db.fetch_add(
                    progress.bytes_received,
                    std::sync::atomic::Ordering::Relaxed,
                );
                event_bus.emit(LauncherEvent::DownloadProgress {
                    url: progress.url.clone(),
                    dest: progress.dest.to_string_lossy().into_owned(),
                    bytes_received: prev + progress.bytes_received,
                    total_bytes: Some(total_bytes),
                });
                let _ = version_id.as_str();
            })
            .await?;
        }

        if is_legacy {
            for (name, obj) in &index.objects {
                let object_path = objects_dir.join(obj.hash_prefix()).join(&obj.hash);
                let resource_path = resources_dir.join(name);
                if object_path.exists() && !resource_path.exists() {
                    if let Some(parent) = resource_path.parent() {
                        fs::create_dir_all(parent)
                            .await
                            .map_err(|e| LaunchError::fs("create_dir_all", parent, e))?;
                    }
                    fs::copy(&object_path, &resource_path)
                        .await
                        .map_err(|e| LaunchError::fs("copy", resource_path.clone(), e))?;
                }
            }
        }

        Ok(())
    }

    async fn apply_log4j_fix(&mut self, cancel: CancellationToken) -> Result<(), LaunchError> {
        let profile = match &self.version.profile {
            Some(p) => p,
            None => return Ok(()),
        };

        let logging = match &profile.logging {
            Some(l) => l,
            None => return Ok(()),
        };
        let client_logging = match &logging.client {
            Some(c) => c,
            None => return Ok(()),
        };
        let log_file = match &client_logging.file {
            Some(f) => f,
            None => return Ok(()),
        };

        let minor = match crate::version::parse_minor(&self.version.id) {
            Ok(m) => m,
            Err(_) => return Ok(()),
        };
        let patch = crate::version::parse_patch(&self.version.id).unwrap_or(0);

        if minor > 18 || (minor == 18 && patch >= 1) {
            return Ok(());
        }

        let log4j_id = match &log_file.id {
            Some(id) => id.clone(),
            None => return Ok(()),
        };
        let log4j_url = match &log_file.url {
            Some(u) => u.clone(),
            None => return Ok(()),
        };

        let log4j_path = self
            .game_dir
            .join("assets")
            .join("log_configs")
            .join(&log4j_id);

        if !log4j_path.exists() {
            if let Some(parent) = log4j_path.parent() {
                fs::create_dir_all(parent)
                    .await
                    .map_err(|e| LaunchError::fs("create_dir_all", parent, e))?;
            }
            let mgr = DownloadManager::new(DownloadConfig::default())
                .map_err(|e| LaunchError::Other(e.to_string()))?;
            let mut task = DownloadTask::new(log4j_url, log4j_path.clone());
            if let Some(sha1) = &log_file.sha1 {
                task = task.with_sha1(sha1.clone());
            }
            mgr.download_one(task, cancel, Arc::new(|_| {})).await?;
        }

        if let Some(arg_template) = &client_logging.argument {
            let arg = arg_template.replace("${path}", &log4j_path.to_string_lossy());
            self.log4j_jvm_arg = Some(arg);
        }

        Ok(())
    }
}

async fn prune_objects_dir(
    objects_dir: &std::path::Path,
    known_hashes: &std::collections::HashSet<&str>,
) -> Result<(), LaunchError> {
    let mut top_dir = match fs::read_dir(objects_dir).await {
        Ok(d) => d,
        Err(_) => return Ok(()),
    };

    while let Some(prefix_entry) = top_dir
        .next_entry()
        .await
        .map_err(|e| LaunchError::fs("read_dir", objects_dir.to_path_buf(), e))?
    {
        if !prefix_entry
            .file_type()
            .await
            .map(|t| t.is_dir())
            .unwrap_or(false)
        {
            continue;
        }

        let mut sub_dir = match fs::read_dir(prefix_entry.path()).await {
            Ok(d) => d,
            Err(_) => continue,
        };

        while let Some(obj_entry) = sub_dir
            .next_entry()
            .await
            .map_err(|e| LaunchError::fs("read_dir", prefix_entry.path(), e))?
        {
            let path = obj_entry.path();
            if !path.is_file() {
                continue;
            }

            let filename = match path.file_name().and_then(|n| n.to_str()) {
                Some(n) => n.to_string(),
                None => {
                    let _ = fs::remove_file(&path).await;
                    continue;
                }
            };

            if !known_hashes.contains(filename.as_str()) {
                let _ = fs::remove_file(&path).await;
                continue;
            }

            if filename.len() == 40 {
                match sha1_of_file(&path).await {
                    Ok(actual) if actual != filename => {
                        let _ = fs::remove_file(&path).await;
                    }
                    _ => {}
                }
            }
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[tokio::test]
    async fn prune_removes_orphaned_file() {
        let dir = tempdir().unwrap();
        let objects = dir.path().join("objects");
        let prefix_dir = objects.join("ab");
        fs::create_dir_all(&prefix_dir).await.unwrap();

        let orphan = prefix_dir.join("abcdef1234567890abcdef1234567890abcdef12");
        fs::write(&orphan, b"orphan").await.unwrap();

        let known = std::collections::HashSet::new();
        prune_objects_dir(&objects, &known).await.unwrap();

        assert!(!orphan.exists());
    }

    #[tokio::test]
    async fn prune_keeps_valid_file() {
        use crate::integrity::sha1_of_bytes;

        let dir = tempdir().unwrap();
        let objects = dir.path().join("objects");
        let data = b"test asset data";
        let hash = sha1_of_bytes(data);
        let prefix = &hash[..2];
        let prefix_dir = objects.join(prefix);
        fs::create_dir_all(&prefix_dir).await.unwrap();

        let path = prefix_dir.join(&hash);
        fs::write(&path, data).await.unwrap();

        let mut known = std::collections::HashSet::new();
        known.insert(hash.as_str());
        prune_objects_dir(&objects, &known).await.unwrap();

        assert!(path.exists());
    }
}
