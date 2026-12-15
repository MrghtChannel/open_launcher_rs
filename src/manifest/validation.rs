use super::{Manifest, file_matches};
use crate::{error::LaunchError, manifest::schema::internal::HashAlgorithm};
use std::path::{Component, Path};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileStatus {
    Valid,
    Missing,
    Changed,
    InvalidPath,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VerificationReport {
    pub valid: Vec<String>,
    pub missing: Vec<String>,
    pub changed: Vec<String>,
    pub extra: Vec<String>,
}

pub fn validate_manifest(manifest: &Manifest) -> Result<(), LaunchError> {
    if manifest.name.trim().is_empty() {
        return Err(LaunchError::Other("manifest name is empty".into()));
    }
    if manifest.source_format == super::ManifestFormat::OpenLauncher
        && (manifest.schema_version != 1
            || manifest.id.trim().is_empty()
            || manifest.version.trim().is_empty())
    {
        return Err(LaunchError::Other(
            "Open Launcher manifest requires schema_version 1, id, and version".into(),
        ));
    }
    for (name, file) in &manifest.files {
        validate_path(name)?;
        let expected = match file.hash_algorithm {
            HashAlgorithm::Sha1 => 40,
            HashAlgorithm::Sha256 => 64,
        };
        if file.hash.len() != expected || !file.hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(LaunchError::Other(format!(
                "invalid hash for manifest file {name}"
            )));
        }
        if let Some(url) = &file.url {
            if reqwest::Url::parse(url).is_err() {
                return Err(LaunchError::Other(format!("invalid source URL for {name}")));
            }
        }
    }
    Ok(())
}
fn validate_path(name: &str) -> Result<(), LaunchError> {
    let path = Path::new(name);
    if name.is_empty()
        || name.contains('\\')
        || path
            .components()
            .any(|c| !matches!(c, Component::Normal(_)))
    {
        return Err(LaunchError::Other(format!("unsafe manifest path: {name}")));
    }
    Ok(())
}

pub async fn verify_manifest(
    manifest: &Manifest,
    root: &Path,
) -> Result<VerificationReport, LaunchError> {
    validate_manifest(manifest)?;
    let mut report = VerificationReport::default();
    let mut expected = std::collections::BTreeSet::new();
    for (name, record) in &manifest.files {
        let path = root.join(name);
        expected.insert(path.clone());
        match tokio::fs::metadata(&path).await {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => report.missing.push(name.clone()),
            Err(e) => return Err(LaunchError::fs("metadata", &path, e)),
            Ok(_) => {
                if file_matches(&path, record).await? {
                    report.valid.push(name.clone())
                } else {
                    report.changed.push(name.clone())
                }
            }
        }
    }
    let mut dirs = vec![root.to_path_buf()];
    while let Some(dir) = dirs.pop() {
        let mut entries = tokio::fs::read_dir(&dir)
            .await
            .map_err(|e| LaunchError::fs("read_dir", &dir, e))?;
        while let Some(entry) = entries
            .next_entry()
            .await
            .map_err(|e| LaunchError::fs("read_dir", &dir, e))?
        {
            let path = entry.path();
            let ty = entry
                .file_type()
                .await
                .map_err(|e| LaunchError::fs("file_type", &path, e))?;
            if ty.is_dir() {
                dirs.push(path)
            } else if ty.is_file() && !expected.contains(&path) {
                report.extra.push(
                    path.strip_prefix(root)
                        .unwrap_or(&path)
                        .to_string_lossy()
                        .replace('\\', "/"),
                );
            }
        }
    }
    report.valid.sort();
    report.missing.sort();
    report.changed.sort();
    report.extra.sort();
    Ok(report)
}
