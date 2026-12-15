use httpmock::prelude::*;
use open_launcher::{
    download::{DownloadConfig, DownloadManager, DownloadTask},
    error::LaunchError,
    mojang::{AssetIndexFile, AssetObject, VersionManifest},
    runtime::recovery::{StagedInstall, cleanup_stale_staging},
};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tempfile::tempdir;
use tokio_util::sync::CancellationToken;

fn sha1_hex(data: &[u8]) -> String {
    use sha1::Digest;
    format!("{:x}", sha1::Sha1::digest(data))
}

#[tokio::test]
async fn download_single_file_ok() {
    let server = MockServer::start_async().await;
    let content = b"hello from server";
    let hash = sha1_hex(content);

    let _mock = server
        .mock_async(|when, then| {
            when.method(GET).path("/file.jar");
            then.status(200).body(content);
        })
        .await;

    let dir = tempdir().unwrap();
    let dest = dir.path().join("file.jar");

    let mgr = DownloadManager::new(DownloadConfig::default()).unwrap();
    let task = DownloadTask::new(format!("{}/file.jar", server.base_url()), dest.clone())
        .with_sha1(hash.clone());

    mgr.download_one(task, CancellationToken::new(), Arc::new(|_| {}))
        .await
        .unwrap();

    assert!(dest.exists());
    let actual_hash = sha1_hex(&tokio::fs::read(&dest).await.unwrap());
    assert_eq!(actual_hash, hash);
}

#[tokio::test]
async fn download_sha1_mismatch_retries_then_fails() {
    let server = MockServer::start_async().await;

    let _mock = server
        .mock_async(|when, then| {
            when.method(GET).path("/bad.jar");
            then.status(200).body(b"wrong content");
        })
        .await;

    let dir = tempdir().unwrap();
    let dest = dir.path().join("bad.jar");

    let mgr = DownloadManager::new(DownloadConfig {
        max_retries: 2,
        retry_delay: Duration::from_millis(10),
        ..Default::default()
    })
    .unwrap();

    let task = DownloadTask::new(format!("{}/bad.jar", server.base_url()), dest.clone())
        .with_sha1("0000000000000000000000000000000000000000".to_string());

    let result = mgr
        .download_one(task, CancellationToken::new(), Arc::new(|_| {}))
        .await;

    assert!(
        result.is_err(),
        "expected error after retries exhausted, got Ok"
    );

    let part = dir.path().join("bad.jar.part");
    assert!(!part.exists(), ".part file should be cleaned up");
}

#[tokio::test]
async fn download_http_404_fails_immediately() {
    let server = MockServer::start_async().await;

    let _mock = server
        .mock_async(|when, then| {
            when.method(GET).path("/missing.jar");
            then.status(404).body(b"not found");
        })
        .await;

    let dir = tempdir().unwrap();
    let task = DownloadTask::new(
        format!("{}/missing.jar", server.base_url()),
        dir.path().join("missing.jar"),
    );

    let mgr = DownloadManager::new(DownloadConfig::default()).unwrap();
    let result = mgr
        .download_one(task, CancellationToken::new(), Arc::new(|_| {}))
        .await;

    assert!(matches!(
        result,
        Err(LaunchError::HttpStatus { status: 404, .. })
            | Err(LaunchError::DownloadExhausted { .. })
    ));
}

#[tokio::test]
async fn download_cancelled_mid_flight() {
    let server = MockServer::start_async().await;

    let _mock = server
        .mock_async(|when, then| {
            when.method(GET).path("/file.jar");
            then.status(200).body(b"some data");
        })
        .await;

    let dir = tempdir().unwrap();
    let token = CancellationToken::new();

    token.cancel();

    let task = DownloadTask::new(
        format!("{}/file.jar", server.base_url()),
        dir.path().join("file.jar"),
    );

    let mgr = DownloadManager::new(DownloadConfig::default()).unwrap();
    let result = mgr.download_one(task, token, Arc::new(|_| {})).await;

    assert!(result.is_err(), "expected cancellation error, got Ok");
}

#[tokio::test]
async fn download_all_parallel() {
    let server = MockServer::start_async().await;

    for name in ["a.txt", "b.txt", "c.txt"] {
        let body = name.as_bytes().to_vec();
        server
            .mock_async(move |when, then| {
                when.method(GET).path(format!("/{name}"));
                then.status(200).body(body.clone());
            })
            .await;
    }

    let dir = tempdir().unwrap();
    let tasks: Vec<DownloadTask> = ["a.txt", "b.txt", "c.txt"]
        .iter()
        .map(|name| {
            DownloadTask::new(
                format!("{}/{name}", server.base_url()),
                dir.path().join(name),
            )
        })
        .collect();

    let mgr = DownloadManager::new(DownloadConfig {
        max_concurrent: 3,
        ..Default::default()
    })
    .unwrap();

    mgr.download_all(tasks, CancellationToken::new(), |_| {})
        .await
        .unwrap();

    for name in ["a.txt", "b.txt", "c.txt"] {
        assert!(dir.path().join(name).exists(), "{name} should exist");
    }
}

#[tokio::test]
async fn download_progress_callback_called() {
    let server = MockServer::start_async().await;

    let _mock = server
        .mock_async(|when, then| {
            when.method(GET).path("/prog.bin");
            then.status(200).body(vec![0u8; 1024]);
        })
        .await;

    let dir = tempdir().unwrap();
    let call_count = Arc::new(std::sync::atomic::AtomicU32::new(0));
    let cc = Arc::clone(&call_count);

    let mgr = DownloadManager::new(DownloadConfig::default()).unwrap();
    let task = DownloadTask::new(
        format!("{}/prog.bin", server.base_url()),
        dir.path().join("prog.bin"),
    );

    mgr.download_one(
        task,
        CancellationToken::new(),
        Arc::new(move |_| {
            cc.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }),
    )
    .await
    .unwrap();

    assert!(
        call_count.load(std::sync::atomic::Ordering::Relaxed) > 0,
        "progress callback was never called"
    );
}

#[tokio::test]
async fn version_manifest_served_and_parsed() {
    let server = MockServer::start_async().await;

    let manifest_json = serde_json::json!({
        "latest": { "release": "1.20.4", "snapshot": "24w14a" },
        "versions": [
            {
                "id": "1.20.4",
                "type": "release",
                "url": format!("{}/1.20.4.json", server.base_url()),
                "time": "2024-01-01T00:00:00+00:00",
                "releaseTime": "2023-12-07T12:56:20+00:00",
                "sha1": "aabbcc",
                "complianceLevel": 1
            }
        ]
    });

    let _mock = server
        .mock_async(|when, then| {
            when.method(GET).path("/version_manifest_v2.json");
            then.status(200)
                .header("content-type", "application/json")
                .json_body(manifest_json.clone());
        })
        .await;

    let client = reqwest::Client::new();
    let response = client
        .get(format!("{}/version_manifest_v2.json", server.base_url()))
        .send()
        .await
        .unwrap();

    let manifest: VersionManifest = response.json().await.unwrap();
    assert_eq!(manifest.latest.release, "1.20.4");
    assert!(manifest.find_version("1.20.4").is_some());
    assert!(manifest.find_version("1.19.4").is_none());
}

#[tokio::test]
async fn asset_index_parsed_correctly() {
    let json = serde_json::json!({
        "objects": {
            "minecraft/sounds/ambient/cave/cave1.ogg": {
                "hash": "1df0c37c5c7c89d6b5c08bf0e8e929f0c38b16a7",
                "size": 69838
            },
            "minecraft/sounds/ambient/cave/cave2.ogg": {
                "hash": "2df0c37c5c7c89d6b5c08bf0e8e929f0c38b16b8",
                "size": 50000
            }
        }
    });

    let index: AssetIndexFile = serde_json::from_value(json).unwrap();
    assert_eq!(index.objects.len(), 2);

    let obj = index
        .objects
        .get("minecraft/sounds/ambient/cave/cave1.ogg")
        .unwrap();
    assert_eq!(obj.hash_prefix(), "1d");
    assert!(obj.cdn_url().contains("1df0c37c"));
    assert_eq!(obj.size, 69838);
}

#[tokio::test]
async fn staged_install_full_lifecycle() {
    let dir = tempdir().unwrap();
    let final_dir = dir.path().join("versions").join("1.20.4");

    let staged = StagedInstall::new(final_dir.clone()).await.unwrap();
    assert!(staged.dir.exists());
    assert!(!final_dir.exists());

    tokio::fs::write(staged.dir.join("1.20.4.json"), b"{\"id\":\"1.20.4\"}")
        .await
        .unwrap();

    staged.commit().await.unwrap();

    assert!(final_dir.exists());
    assert!(final_dir.join("1.20.4.json").exists());
}

#[tokio::test]
async fn staged_install_drop_without_commit_cleans_up() {
    let dir = tempdir().unwrap();
    let final_dir = dir.path().join("versions").join("1.20.4");

    let stage_dir = {
        let staged = StagedInstall::new(final_dir.clone()).await.unwrap();
        tokio::fs::write(staged.dir.join("partial.txt"), b"partial")
            .await
            .unwrap();
        staged.dir.clone()
    };

    assert!(
        !stage_dir.exists(),
        "staging dir should be cleaned up on drop"
    );
    assert!(
        !final_dir.exists(),
        "final dir should not exist after uncommitted drop"
    );
}

#[tokio::test]
async fn staged_install_commit_replaces_existing() {
    let dir = tempdir().unwrap();
    let final_dir = dir.path().join("versions").join("1.20.4");

    tokio::fs::create_dir_all(&final_dir).await.unwrap();
    tokio::fs::write(final_dir.join("old.json"), b"{\"old\":true}")
        .await
        .unwrap();

    let staged = StagedInstall::new(final_dir.clone()).await.unwrap();
    tokio::fs::write(staged.dir.join("new.json"), b"{\"new\":true}")
        .await
        .unwrap();
    staged.commit().await.unwrap();

    assert!(final_dir.join("new.json").exists());
    assert!(!final_dir.join("old.json").exists());
}

#[tokio::test]
async fn cleanup_stale_staging_dirs() {
    let dir = tempdir().unwrap();
    let versions = dir.path().join("versions");
    tokio::fs::create_dir_all(&versions).await.unwrap();

    tokio::fs::create_dir_all(versions.join("1.20.4.staging"))
        .await
        .unwrap();
    tokio::fs::create_dir_all(versions.join("1.19.4.backup"))
        .await
        .unwrap();

    tokio::fs::create_dir_all(versions.join("1.20.4"))
        .await
        .unwrap();

    let count = cleanup_stale_staging(&versions).await.unwrap();
    assert_eq!(count, 2, "expected 2 stale dirs removed");

    assert!(!versions.join("1.20.4.staging").exists());
    assert!(!versions.join("1.19.4.backup").exists());
    assert!(
        versions.join("1.20.4").exists(),
        "real version dir must not be removed"
    );
}

#[tokio::test]
async fn batch_download_cancellation() {
    let server = MockServer::start_async().await;

    for i in 0..10u32 {
        server
            .mock_async(move |when, then| {
                when.method(GET).path(format!("/file{i}.bin"));
                then.status(200).body(vec![0u8; 512]);
            })
            .await;
    }

    let dir = tempdir().unwrap();
    let token = CancellationToken::new();
    token.cancel();

    let tasks: Vec<DownloadTask> = (0..10u32)
        .map(|i| {
            DownloadTask::new(
                format!("{}/file{i}.bin", server.base_url()),
                dir.path().join(format!("file{i}.bin")),
            )
        })
        .collect();

    let mgr = DownloadManager::new(DownloadConfig::default()).unwrap();
    let result = mgr.download_all(tasks, token, |_| {}).await;

    assert!(result.is_err(), "expected cancellation error");
}

#[tokio::test]
async fn integrity_check_after_download() {
    use open_launcher::integrity::{FileStatus, check_file};

    let server = MockServer::start_async().await;
    let content = b"integrity test content";
    let hash = sha1_hex(content);

    let _mock = server
        .mock_async(|when, then| {
            when.method(GET).path("/check.bin");
            then.status(200).body(content);
        })
        .await;

    let dir = tempdir().unwrap();
    let dest = dir.path().join("check.bin");

    let mgr = DownloadManager::new(DownloadConfig::default()).unwrap();
    let task = DownloadTask::new(format!("{}/check.bin", server.base_url()), dest.clone())
        .with_sha1(hash.clone());

    mgr.download_one(task, CancellationToken::new(), Arc::new(|_| {}))
        .await
        .unwrap();

    let status = check_file(&dest, Some(&hash), Some(content.len() as u64)).await;
    assert_eq!(status, FileStatus::Ok);
}

#[tokio::test]
async fn integrity_corrupted_file_detected() {
    use open_launcher::integrity::{FileStatus, check_file};

    let dir = tempdir().unwrap();
    let path = dir.path().join("corrupted.bin");
    tokio::fs::write(&path, b"wrong content").await.unwrap();

    let status = check_file(
        &path,
        Some("0000000000000000000000000000000000000000"),
        None,
    )
    .await;
    assert_eq!(status, FileStatus::Corrupted);
}
