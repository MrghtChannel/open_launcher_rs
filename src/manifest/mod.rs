pub mod adapters;
mod parser;
pub mod schema;
mod validation;

pub use parser::{Manifest, ManifestFormat};
pub use validation::{FileStatus, VerificationReport, validate_manifest};

use crate::{
    error::LaunchError,
    integrity::{sha1_of_file, sha256_of_file},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateAction {
    Download,
    Replace,
    Delete,
    Skip,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedFile {
    pub path: String,
    pub action: UpdateAction,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdatePlan {
    pub files: Vec<PlannedFile>,
}

pub async fn plan_update(
    desired: &Manifest,
    previous: Option<&Manifest>,
    directory: &Path,
    verify: bool,
    replace: bool,
) -> Result<UpdatePlan, LaunchError> {
    validate_manifest(desired)?;
    let mut files = Vec::new();
    for (name, entry) in &desired.files {
        let path = safe_join(directory, name)?;
        if !path.exists() {
            files.push(PlannedFile {
                path: name.clone(),
                action: UpdateAction::Download,
            });
            continue;
        }
        if !verify {
            files.push(PlannedFile {
                path: name.clone(),
                action: UpdateAction::Skip,
            });
            continue;
        }
        if file_matches(&path, entry).await? {
            files.push(PlannedFile {
                path: name.clone(),
                action: UpdateAction::Skip,
            });
        } else {
            files.push(PlannedFile {
                path: name.clone(),
                action: if replace {
                    UpdateAction::Replace
                } else {
                    UpdateAction::Skip
                },
            });
        }
    }
    if let Some(old) = previous {
        for name in old.files.keys() {
            if !desired.files.contains_key(name) {
                files.push(PlannedFile {
                    path: name.clone(),
                    action: UpdateAction::Delete,
                });
            }
        }
    }
    files.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(UpdatePlan { files })
}

pub async fn file_matches(
    path: &Path,
    record: &schema::internal::ManifestFile,
) -> Result<bool, LaunchError> {
    let meta = match tokio::fs::metadata(path).await {
        Ok(meta) if meta.is_file() => meta,
        Ok(_) => return Ok(false),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(LaunchError::fs("metadata", path, e)),
    };
    if meta.len() != record.size {
        return Ok(false);
    }
    let hash = match record.hash_algorithm {
        schema::internal::HashAlgorithm::Sha1 => sha1_of_file(path).await?,
        schema::internal::HashAlgorithm::Sha256 => sha256_of_file(path).await?,
    };
    Ok(hash.eq_ignore_ascii_case(&record.hash))
}

fn safe_join(root: &Path, relative: &str) -> Result<PathBuf, LaunchError> {
    let path = Path::new(relative);
    if relative.is_empty()
        || relative.contains('\\')
        || path
            .components()
            .any(|c| !matches!(c, std::path::Component::Normal(_)))
    {
        return Err(LaunchError::Other(format!(
            "unsafe manifest path: {relative}"
        )));
    }
    Ok(root.join(path))
}

pub fn managed_paths(manifest: &Manifest) -> BTreeSet<String> {
    manifest.files.keys().cloned().collect()
}

pub fn empty_manifest(
    id: impl Into<String>,
    name: impl Into<String>,
    version: impl Into<String>,
) -> Manifest {
    let mut m = Manifest::new_internal(id, name, version);
    m.files = BTreeMap::new();
    m
}

pub async fn import_zip(
    archive: &Path,
    destination: &Path,
    manifest_relative_path: &str,
    limits: &crate::extract::ExtractionConfig,
) -> Result<Manifest, LaunchError> {
    safe_join(destination, manifest_relative_path)?;
    if tokio::fs::try_exists(destination)
        .await
        .map_err(|e| LaunchError::fs("exists", destination, e))?
    {
        return Err(LaunchError::Other(format!(
            "ZIP import destination already exists: {}",
            destination.display()
        )));
    }
    static NEXT_IMPORT_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let staging = destination.with_extension(format!(
        "import-{}-{}",
        std::process::id(),
        NEXT_IMPORT_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    tokio::fs::create_dir_all(&staging)
        .await
        .map_err(|e| LaunchError::fs("create_dir_all", &staging, e))?;
    let result = async {
        crate::extract::extract_all(archive, &staging, limits).await?;
        let manifest = Manifest::from_file(staging.join(manifest_relative_path)).await?;
        if let Some(parent) = destination.parent() {
            tokio::fs::create_dir_all(parent)
                .await
                .map_err(|e| LaunchError::fs("create_dir_all", parent, e))?;
        }
        tokio::fs::rename(&staging, destination)
            .await
            .map_err(|e| LaunchError::fs("rename", destination, e))?;
        Ok::<Manifest, LaunchError>(manifest)
    }
    .await;
    if result.is_err() {
        let _ = tokio::fs::remove_dir_all(&staging).await;
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::{
        schema::internal::{HashAlgorithm, ManifestFile},
        validation::verify_manifest,
    };
    use tempfile::tempdir;

    const OLD: &str = r#"{"pack":{"name":"Example Pack","manifest":{"files":{"mods/a.jar":{"hash":"2aae6c35c94fcfb415dbe95f408b9ce91ee846ed","size":11},"config/a.toml":{"hash":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","size":0}}},"client":{"game":{"name":"Example","dir":"example","minecraft":"1.21.11","loader":"fabric","loader_version":"0.18.4","java":21},"_launcher":{"version":"1.0.0"},"update":{"verify":true,"replace":false}}}}"#;

    #[test]
    fn reads_legacy_shape_and_preserves_flags_and_game() {
        let m = Manifest::from_json(OLD).unwrap();
        assert_eq!(m.name, "Example Pack");
        assert_eq!(m.files["mods/a.jar"].hash_algorithm, HashAlgorithm::Sha1);
        assert_eq!(
            m.files["config/a.toml"].hash_algorithm,
            HashAlgorithm::Sha256
        );
        assert_eq!(
            m.minecraft.as_ref().unwrap().minecraft.as_deref(),
            Some("1.21.11")
        );
        assert!(m.update.verify);
        assert!(!m.update.replace);
        assert!(m.metadata["legacy_format"]["launcher"]["version"] == "1.0.0");
    }
    #[test]
    fn new_schema_round_trip_and_unknown_schema_rejected() {
        let mut m = empty_manifest("test", "Test", "2");
        m.files.insert(
            "a.bin".into(),
            ManifestFile {
                hash: "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855".into(),
                size: 0,
                hash_algorithm: HashAlgorithm::Sha256,
                url: Some("https://example.test/a.bin".into()),
            },
        );
        let parsed = Manifest::from_json(&m.to_json().unwrap()).unwrap();
        assert_eq!(parsed.files, m.files);
        assert!(
            Manifest::from_json(r#"{"schema_version":99,"id":"a","name":"n","version":"v"}"#)
                .is_err()
        );
    }
    #[tokio::test]
    async fn verifier_reports_missing_changed_valid_and_extra() {
        let d = tempdir().unwrap();
        tokio::fs::create_dir_all(d.path().join("mods"))
            .await
            .unwrap();
        tokio::fs::create_dir_all(d.path().join("config"))
            .await
            .unwrap();
        tokio::fs::write(d.path().join("mods/a.jar"), b"hello world")
            .await
            .unwrap();
        tokio::fs::write(d.path().join("config/a.toml"), b"oops")
            .await
            .unwrap();
        tokio::fs::write(d.path().join("extra"), b"x")
            .await
            .unwrap();
        let m = Manifest::from_json(OLD).unwrap();
        let report = verify_manifest(&m, d.path()).await.unwrap();
        assert_eq!(report.valid, vec!["mods/a.jar"]);
        assert_eq!(report.changed, vec!["config/a.toml"]);
        assert_eq!(report.extra, vec!["extra"]);
        assert_eq!(report.missing, Vec::<String>::new());
    }
    #[tokio::test]
    async fn plan_respects_verify_replace_and_only_deletes_managed_paths() {
        let d = tempdir().unwrap();
        tokio::fs::create_dir_all(d.path().join("mods"))
            .await
            .unwrap();
        tokio::fs::write(d.path().join("mods/a.jar"), b"tampered")
            .await
            .unwrap();
        let mut old = empty_manifest("x", "x", "1");
        old.files.insert(
            "removed".into(),
            ManifestFile {
                hash: "0".repeat(64),
                size: 0,
                hash_algorithm: HashAlgorithm::Sha256,
                url: None,
            },
        );
        let new = Manifest::from_json(OLD).unwrap();
        let p = plan_update(&new, Some(&old), d.path(), true, true)
            .await
            .unwrap();
        assert!(
            p.files
                .iter()
                .any(|f| f.path == "mods/a.jar" && f.action == UpdateAction::Replace)
        );
        assert!(
            p.files
                .iter()
                .any(|f| f.path == "config/a.toml" && f.action == UpdateAction::Download)
        );
        assert!(
            p.files
                .iter()
                .any(|f| f.path == "removed" && f.action == UpdateAction::Delete)
        );
    }

    #[tokio::test]
    async fn zip_import_uses_selected_manifest_path_and_commits_after_validation() {
        use std::io::Write;
        let d = tempdir().unwrap();
        let archive = d.path().join("pack.zip");
        let file = std::fs::File::create(&archive).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        let opts = zip::write::SimpleFileOptions::default();
        zip.start_file("release/build.json", opts).unwrap();
        zip.write_all(OLD.as_bytes()).unwrap();
        zip.start_file("release/mods/a.jar", opts).unwrap();
        zip.write_all(b"hello world").unwrap();
        zip.finish().unwrap();

        let dest = d.path().join("installed");
        let manifest = import_zip(
            &archive,
            &dest,
            "release/build.json",
            &crate::extract::ExtractionConfig::default(),
        )
        .await
        .unwrap();
        assert_eq!(manifest.name, "Example Pack");
        assert!(dest.join("release/mods/a.jar").exists());
    }

    #[tokio::test]
    async fn invalid_zip_manifest_does_not_commit_partial_install() {
        use std::io::Write;
        let d = tempdir().unwrap();
        let archive = d.path().join("bad.zip");
        let file = std::fs::File::create(&archive).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        zip.start_file("manifest.json", zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(b"{bad json").unwrap();
        zip.finish().unwrap();
        let dest = d.path().join("installed");
        assert!(
            import_zip(
                &archive,
                &dest,
                "manifest.json",
                &crate::extract::ExtractionConfig::default()
            )
            .await
            .is_err()
        );
        assert!(!dest.exists());
    }
    #[test]
    fn rejects_traversal_paths_and_unknown_hashes() {
        let json = r#"{"pack":{"name":"x","manifest":{"files":{"../bad":{"hash":"0000000000000000000000000000000000000000","size":1}}}}}"#;
        assert!(Manifest::from_json(json).is_err());
        let json = r#"{"pack":{"name":"x","manifest":{"files":{"ok":{"hash":"abc","size":1}}}}}"#;
        assert!(Manifest::from_json(json).is_err());
    }
}
