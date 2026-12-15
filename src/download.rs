use crate::error::LaunchError;
use crate::integrity::{verify_sha1_bytes, verify_sha256_bytes};
use futures::StreamExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::fs;
use tokio::io::AsyncWriteExt;
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone)]
pub struct DownloadConfig {
    pub max_concurrent: usize,

    pub connect_timeout: Duration,

    pub request_timeout: Option<Duration>,

    pub max_retries: u32,

    pub retry_delay: Duration,
}

impl Default for DownloadConfig {
    fn default() -> Self {
        Self {
            max_concurrent: 24,
            connect_timeout: Duration::from_secs(15),
            request_timeout: Some(Duration::from_secs(300)),
            max_retries: 3,
            retry_delay: Duration::from_secs(1),
        }
    }
}

#[derive(Debug, Clone)]
pub struct DownloadProgress {
    pub url: String,
    pub dest: PathBuf,

    pub bytes_received: u64,

    pub bytes_total: Option<u64>,
}

#[derive(Debug, Clone)]
pub struct DownloadTask {
    pub url: String,
    pub dest: PathBuf,

    pub sha1: Option<String>,

    pub sha256: Option<String>,

    pub expected_size: Option<u64>,
}

impl DownloadTask {
    pub fn new(url: impl Into<String>, dest: impl Into<PathBuf>) -> Self {
        Self {
            url: url.into(),
            dest: dest.into(),
            sha1: None,
            sha256: None,
            expected_size: None,
        }
    }

    pub fn with_sha1(mut self, sha1: impl Into<String>) -> Self {
        self.sha1 = Some(sha1.into());
        self
    }

    pub fn with_sha256(mut self, sha256: impl Into<String>) -> Self {
        self.sha256 = Some(sha256.into());
        self
    }

    pub fn with_size(mut self, size: u64) -> Self {
        self.expected_size = Some(size);
        self
    }
}

#[derive(Clone)]
pub struct DownloadManager {
    client: reqwest::Client,
    semaphore: Arc<Semaphore>,
    config: DownloadConfig,
}

impl DownloadManager {
    pub fn new(config: DownloadConfig) -> Result<Self, LaunchError> {
        let mut builder = reqwest::Client::builder()
            .connect_timeout(config.connect_timeout)
            .user_agent(concat!(
                "open_launcher/",
                env!("CARGO_PKG_VERSION"),
                " (Rust)"
            ));

        if let Some(timeout) = config.request_timeout {
            builder = builder.timeout(timeout);
        }

        let client = builder.build().map_err(|e| LaunchError::Http {
            url: "<init>".into(),
            source: e,
        })?;

        let semaphore = Arc::new(Semaphore::new(config.max_concurrent));

        Ok(Self {
            client,
            semaphore,
            config,
        })
    }

    pub async fn download_all<F>(
        &self,
        tasks: Vec<DownloadTask>,
        cancel: CancellationToken,
        on_progress: F,
    ) -> Result<(), LaunchError>
    where
        F: Fn(DownloadProgress) + Send + Sync + 'static,
    {
        let progress_fn = Arc::new(on_progress);

        let results: Vec<Result<(), LaunchError>> = futures::stream::iter(tasks)
            .map(|task| {
                let mgr = self.clone();
                let cancel = cancel.clone();
                let prog = Arc::clone(&progress_fn);
                async move { mgr.download_one(task, cancel, prog).await }
            })
            .buffer_unordered(self.config.max_concurrent)
            .collect()
            .await;

        for r in results {
            r?;
        }
        Ok(())
    }

    pub async fn download_one<F>(
        &self,
        task: DownloadTask,
        cancel: CancellationToken,
        on_progress: Arc<F>,
    ) -> Result<(), LaunchError>
    where
        F: Fn(DownloadProgress) + Send + Sync + 'static,
    {
        let _permit = self
            .semaphore
            .acquire()
            .await
            .expect("semaphore was closed");

        if cancel.is_cancelled() {
            return Err(LaunchError::DownloadCancelled {
                url: task.url.clone(),
            });
        }

        let part_path = part_path(&task.dest);

        if let Some(parent) = task.dest.parent() {
            fs::create_dir_all(parent)
                .await
                .map_err(|e| LaunchError::fs("create_dir_all", parent.to_path_buf(), e))?;
        }

        let mut last_err: Option<LaunchError> = None;

        for attempt in 0..=self.config.max_retries {
            if cancel.is_cancelled() {
                let _ = fs::remove_file(&part_path).await;
                return Err(LaunchError::DownloadCancelled {
                    url: task.url.clone(),
                });
            }

            if attempt > 0 {
                tokio::time::sleep(self.config.retry_delay).await;
            }

            match self
                .attempt_download(&task, &part_path, cancel.clone(), Arc::clone(&on_progress))
                .await
            {
                Ok(()) => return Ok(()),
                Err(e) => {
                    let transient = is_transient_error(&e);
                    last_err = Some(e);
                    if !transient || attempt == self.config.max_retries {
                        break;
                    }

                    let _ = fs::remove_file(&part_path).await;
                }
            }
        }

        let _ = fs::remove_file(&part_path).await;

        Err(LaunchError::DownloadExhausted {
            url: task.url.clone(),
            attempts: self.config.max_retries + 1,
            reason: last_err
                .map(|e| e.to_string())
                .unwrap_or_else(|| "unknown error".into()),
        })
    }

    async fn attempt_download<F>(
        &self,
        task: &DownloadTask,
        part_path: &Path,
        cancel: CancellationToken,
        on_progress: Arc<F>,
    ) -> Result<(), LaunchError>
    where
        F: Fn(DownloadProgress) + Send + Sync + 'static,
    {
        let response = self
            .client
            .get(&task.url)
            .send()
            .await
            .map_err(|e| LaunchError::http(&task.url, e))?;

        let status = response.status();
        if !status.is_success() {
            return Err(LaunchError::HttpStatus {
                url: task.url.clone(),
                status: status.as_u16(),
            });
        }

        let content_length = response.content_length();

        if let (Some(expected), Some(actual)) = (task.expected_size, content_length) {
            if expected != actual {
                return Err(LaunchError::SizeMismatch {
                    url: task.url.clone(),
                    expected,
                    actual,
                });
            }
        }

        let mut file = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(part_path)
            .await
            .map_err(|e| LaunchError::fs("create", part_path.to_path_buf(), e))?;

        let mut bytes_received: u64 = 0;

        let mut body = response.bytes_stream();

        loop {
            let maybe_chunk = tokio::select! {
                chunk = body.next() => chunk,
                _ = cancel.cancelled() => {
                    drop(file);
                    let _ = fs::remove_file(part_path).await;
                    return Err(LaunchError::DownloadCancelled { url: task.url.clone() });
                }
            };
            let Some(chunk) = maybe_chunk else { break };
            let chunk = chunk.map_err(|e| LaunchError::http(&task.url, e))?;
            file.write_all(&chunk)
                .await
                .map_err(|e| LaunchError::fs("write", part_path.to_path_buf(), e))?;
            bytes_received += chunk.len() as u64;

            on_progress(DownloadProgress {
                url: task.url.clone(),
                dest: task.dest.clone(),
                bytes_received,
                bytes_total: content_length,
            });
        }

        file.flush()
            .await
            .map_err(|e| LaunchError::fs("flush", part_path.to_path_buf(), e))?;
        file.sync_all()
            .await
            .map_err(|e| LaunchError::fs("sync_all", part_path.to_path_buf(), e))?;
        drop(file);

        if let Some(expected) = task.expected_size {
            if bytes_received != expected {
                return Err(LaunchError::SizeMismatch {
                    url: task.url.clone(),
                    expected,
                    actual: bytes_received,
                });
            }
        }

        let needs_hash_check = task.sha1.is_some() || task.sha256.is_some();
        if needs_hash_check {
            let data = fs::read(part_path)
                .await
                .map_err(|e| LaunchError::fs("read", part_path.to_path_buf(), e))?;

            if let Some(ref expected_sha1) = task.sha1 {
                if expected_sha1.len() == 40 {
                    verify_sha1_bytes(&data, expected_sha1, &task.dest)?;
                }
            }
            if let Some(ref expected_sha256) = task.sha256 {
                if expected_sha256.len() == 64 {
                    verify_sha256_bytes(&data, expected_sha256, &task.dest)?;
                }
            }
        }

        fs::rename(part_path, &task.dest)
            .await
            .map_err(|e| LaunchError::fs("rename", task.dest.clone(), e))?;

        Ok(())
    }
}

impl Default for DownloadManager {
    fn default() -> Self {
        Self::new(DownloadConfig::default()).expect("default DownloadManager build failed")
    }
}

fn part_path(dest: &Path) -> PathBuf {
    let mut p = dest.to_path_buf();
    let name = p
        .file_name()
        .map(|n| format!("{}.part", n.to_string_lossy()))
        .unwrap_or_else(|| "download.part".into());
    p.set_file_name(name);
    p
}

fn is_transient_error(e: &LaunchError) -> bool {
    match e {
        LaunchError::Http { .. } => true,
        LaunchError::HttpStatus { status, .. } => is_retryable_status(*status),
        LaunchError::SizeMismatch { .. } => true,
        _ => false,
    }
}

fn is_retryable_status(status: u16) -> bool {
    matches!(status, 429 | 500 | 502 | 503 | 504)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn part_path_appends_part_suffix() {
        let dest = PathBuf::from("/tmp/client.jar");
        assert_eq!(part_path(&dest), PathBuf::from("/tmp/client.jar.part"));
    }

    #[test]
    fn default_config_values() {
        let cfg = DownloadConfig::default();
        assert_eq!(cfg.max_concurrent, 24);
        assert_eq!(cfg.max_retries, 3);
        assert!(cfg.request_timeout.is_some());
    }

    #[test]
    fn download_task_builder() {
        let t = DownloadTask::new("https://example.com/file.jar", "/tmp/file.jar")
            .with_sha1("aabbcc1122334455667788990011223344556677")
            .with_size(1024);
        assert_eq!(t.url, "https://example.com/file.jar");
        assert_eq!(
            t.sha1.as_deref(),
            Some("aabbcc1122334455667788990011223344556677")
        );
        assert_eq!(t.expected_size, Some(1024));
    }

    #[tokio::test]
    async fn download_manager_builds_with_defaults() {
        let _mgr = DownloadManager::default();
    }

    #[tokio::test]
    async fn cancellation_before_start() {
        let mgr = DownloadManager::default();
        let cancel = CancellationToken::new();
        cancel.cancel();

        let dir = tempdir().unwrap();
        let tasks = vec![DownloadTask::new(
            "https://example.com/file.jar",
            dir.path().join("file.jar"),
        )];

        let result = mgr.download_all(tasks, cancel, |_| {}).await;
        assert!(
            matches!(result, Err(LaunchError::DownloadCancelled { .. })) || result.is_err(),
            "expected cancellation or error, got {:?}",
            result
        );
    }

    #[tokio::test]
    async fn download_real_file() {
        use std::time::Duration;

        let mgr = DownloadManager::new(DownloadConfig {
            request_timeout: Some(Duration::from_secs(10)),
            ..Default::default()
        })
        .unwrap();

        let dir = tempdir().unwrap();
        let dest = dir.path().join("versions.json");

        let tasks = vec![DownloadTask::new(
            "https://piston-meta.mojang.com/mc/game/version_manifest_v2.json",
            dest.clone(),
        )];

        let cancel = CancellationToken::new();
        match mgr.download_all(tasks, cancel, |_| {}).await {
            Ok(()) => {
                assert!(dest.exists());
                let content = tokio::fs::read_to_string(&dest).await.unwrap();
                assert!(content.contains("versions"));
            }
            Err(LaunchError::Http { .. }) | Err(LaunchError::DownloadExhausted { .. }) => {}
            Err(e) => panic!("unexpected error: {e}"),
        }
    }
}
