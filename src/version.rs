use crate::download::{DownloadConfig, DownloadManager, DownloadTask};
use crate::error::LaunchError;
use crate::extract::{ExtractionConfig, extract_file};
use crate::mojang::{ForgeInstallProfile, VersionManifest, VersionMetadata};
use std::path::PathBuf;
use tokio::fs;
use tokio_util::sync::CancellationToken;

use crate::Launcher;

#[derive(Debug, Clone)]
pub struct Version {
    pub minecraft_version: String,

    pub loader: Option<String>,
    pub loader_version: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct ForgeVersion {
    pub enabled: bool,
    pub combined: String,
    pub version_path: PathBuf,
    pub install_profile: Option<ForgeInstallProfile>,

    pub legacy: bool,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct NeoForgeVersion {
    pub enabled: bool,
    pub combined: String,
    pub version_path: PathBuf,
    pub install_profile: Option<ForgeInstallProfile>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct FabricVersion {
    pub enabled: bool,
    pub combined: String,
    pub version_path: PathBuf,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct QuiltVersion {
    pub enabled: bool,
    pub combined: String,
    pub version_path: PathBuf,
}

pub(crate) struct InternalVersion {
    pub id: String,
    pub loader_version: String,

    pub profile: Option<VersionMetadata>,

    pub modded_profile: Option<VersionMetadata>,
    pub forge: ForgeVersion,
    pub neoforge: NeoForgeVersion,
    pub fabric: FabricVersion,
    pub quilt: QuiltVersion,
}

impl InternalVersion {
    pub async fn load(
        game_dir: &PathBuf,
        id: &str,
        loader: &str,
        loader_version: &str,
    ) -> Result<Self, LaunchError> {
        let profile = try_load_metadata(
            &game_dir
                .join("versions")
                .join(id)
                .join(format!("{id}.json")),
            id,
        )
        .await?;

        let (forge, neoforge, fabric, quilt, modded_profile) =
            load_loader_state(game_dir, id, loader, loader_version).await?;

        Ok(InternalVersion {
            id: id.to_string(),
            loader_version: loader_version.to_string(),
            profile,
            modded_profile,
            forge,
            neoforge,
            fabric,
            quilt,
        })
    }

    pub fn effective_profile(&self) -> Option<&VersionMetadata> {
        self.modded_profile.as_ref().or(self.profile.as_ref())
    }
}

pub(crate) fn parse_minor(version: &str) -> Result<u32, LaunchError> {
    let parts: Vec<&str> = version.split('.').collect();
    if parts.len() < 2 || parts[0] != "1" {
        return Err(LaunchError::InvalidVersionString {
            version: version.to_string(),
            reason: "expected '1.X' or '1.X.Y' format",
        });
    }
    parts[1]
        .parse::<u32>()
        .map_err(|_| LaunchError::InvalidVersionString {
            version: version.to_string(),
            reason: "minor version component is not a number",
        })
}

pub(crate) fn parse_patch(version: &str) -> Result<u32, LaunchError> {
    let parts: Vec<&str> = version.split('.').collect();
    if parts.len() < 3 {
        return Ok(0);
    }

    let patch_str = parts[2].split('-').next().unwrap_or("0");
    patch_str
        .parse::<u32>()
        .map_err(|_| LaunchError::InvalidVersionString {
            version: version.to_string(),
            reason: "patch version component is not a number",
        })
}

pub(crate) fn uses_new_natives(minecraft_version: &str) -> bool {
    parse_minor(minecraft_version)
        .map(|m| m >= 19)
        .unwrap_or(false)
}

pub(crate) fn is_legacy_forge(minecraft_version: &str, forge_version: &str) -> bool {
    let minor = match parse_minor(minecraft_version) {
        Ok(m) => m,
        Err(_) => return false,
    };
    let patch = match parse_patch(minecraft_version) {
        Ok(p) => p,
        Err(_) => return false,
    };

    let forge_patch: u32 = forge_version
        .split('.')
        .nth(3)
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);

    minor < 12 || (minor == 12 && patch < 2) || (minor == 12 && patch == 2 && forge_patch <= 2847)
}

async fn load_loader_state(
    game_dir: &PathBuf,
    id: &str,
    loader: &str,
    loader_version: &str,
) -> Result<
    (
        ForgeVersion,
        NeoForgeVersion,
        FabricVersion,
        QuiltVersion,
        Option<VersionMetadata>,
    ),
    LaunchError,
> {
    let mut modded_profile: Option<VersionMetadata> = None;

    let forge = if loader == "forge" {
        let combined = format!("forge-{id}-{loader_version}");
        let version_path = game_dir.join("versions").join(&combined);
        let legacy = is_legacy_forge(id, loader_version);

        let profile_path = version_path.join(format!("{combined}.json"));
        modded_profile = try_load_metadata(&profile_path, &combined).await?;

        let install_profile =
            try_load_forge_install_profile(&version_path.join("install_profile.json")).await?;

        ForgeVersion {
            enabled: true,
            combined,
            version_path,
            install_profile,
            legacy,
        }
    } else {
        ForgeVersion::default()
    };

    let neoforge = if loader == "neoforge" {
        let combined = format!("neoforge-{loader_version}");
        let version_path = game_dir.join("versions").join(&combined);

        let profile_path = version_path.join(format!("{combined}.json"));
        modded_profile = try_load_metadata(&profile_path, &combined).await?;

        let install_profile =
            try_load_forge_install_profile(&version_path.join("install_profile.json")).await?;

        NeoForgeVersion {
            enabled: true,
            combined,
            version_path,
            install_profile,
        }
    } else {
        NeoForgeVersion::default()
    };

    let fabric = if loader == "fabric" {
        let combined = format!("fabric-loader-{id}-{loader_version}");
        let version_path = game_dir.join("versions").join(&combined);

        let profile_path = version_path.join(format!("{combined}.json"));
        modded_profile = try_load_metadata(&profile_path, &combined).await?;

        FabricVersion {
            enabled: true,
            combined,
            version_path,
        }
    } else {
        FabricVersion::default()
    };

    let quilt = if loader == "quilt" {
        let combined = format!("quilt-loader-{loader_version}");
        let version_path = game_dir.join("versions").join(&combined);

        let profile_path = version_path.join(format!("{combined}.json"));
        modded_profile = try_load_metadata(&profile_path, &combined).await?;

        QuiltVersion {
            enabled: true,
            combined,
            version_path,
        }
    } else {
        QuiltVersion::default()
    };

    Ok((forge, neoforge, fabric, quilt, modded_profile))
}

async fn try_load_metadata(
    path: &PathBuf,
    context: &str,
) -> Result<Option<VersionMetadata>, LaunchError> {
    if !path.exists() {
        return Ok(None);
    }
    let raw = fs::read_to_string(path)
        .await
        .map_err(|e| LaunchError::fs("read", path.clone(), e))?;
    let meta: VersionMetadata = serde_json::from_str(&raw)
        .map_err(|e| LaunchError::json(format!("version metadata for {context}"), e))?;
    Ok(Some(meta))
}

async fn try_load_forge_install_profile(
    path: &PathBuf,
) -> Result<Option<ForgeInstallProfile>, LaunchError> {
    if !path.exists() {
        return Ok(None);
    }
    let raw = fs::read_to_string(path)
        .await
        .map_err(|e| LaunchError::fs("read", path.clone(), e))?;
    let profile: ForgeInstallProfile =
        serde_json::from_str(&raw).map_err(|e| LaunchError::json(path.display().to_string(), e))?;
    Ok(Some(profile))
}

impl Launcher {
    pub async fn install_version(&mut self, cancel: CancellationToken) -> Result<(), LaunchError> {
        let version_id = self.version.id.clone();

        self.emit_event(crate::events::LauncherEvent::InstallationStarted {
            version: version_id.clone(),
        });

        fs::create_dir_all(self.game_dir.join("versions").join(&version_id))
            .await
            .map_err(|e| {
                LaunchError::fs(
                    "create_dir_all",
                    self.game_dir.join("versions").join(&version_id),
                    e,
                )
            })?;

        self.download_version_metadata(cancel.clone()).await?;
        self.download_client_jar(cancel.clone()).await?;
        self.install_modded_versions(cancel.clone()).await?;

        self.emit_event(crate::events::LauncherEvent::InstallationCompleted {
            version: version_id,
        });

        Ok(())
    }

    async fn download_version_metadata(
        &mut self,
        cancel: CancellationToken,
    ) -> Result<(), LaunchError> {
        let version_json_path = self
            .game_dir
            .join("versions")
            .join(&self.version.id)
            .join(format!("{}.json", self.version.id));

        if version_json_path.exists() {
            if self.version.profile.is_none() {
                self.version.profile =
                    try_load_metadata(&version_json_path, &self.version.id).await?;
            }
            return Ok(());
        }

        let manifest_url = "https://piston-meta.mojang.com/mc/game/version_manifest_v2.json";

        let response = self
            .http_client
            .get(manifest_url)
            .send()
            .await
            .map_err(|e| LaunchError::http(manifest_url, e))?;

        if !response.status().is_success() {
            return Err(LaunchError::HttpStatus {
                url: manifest_url.into(),
                status: response.status().as_u16(),
            });
        }

        let manifest: VersionManifest = response
            .json()
            .await
            .map_err(|e| LaunchError::http(manifest_url, e))?;

        let entry = manifest.find_version(&self.version.id).ok_or_else(|| {
            LaunchError::VersionNotFound {
                version: self.version.id.clone(),
            }
        })?;

        let mgr = DownloadManager::new(DownloadConfig::default())
            .map_err(|e| LaunchError::Other(e.to_string()))?;

        let task = DownloadTask::new(entry.url.clone(), version_json_path.clone())
            .with_sha1(entry.sha1.clone().unwrap_or_default());

        mgr.download_one(task, cancel, std::sync::Arc::new(|_| {}))
            .await?;

        self.version.profile = try_load_metadata(&version_json_path, &self.version.id).await?;

        Ok(())
    }

    async fn download_client_jar(&mut self, cancel: CancellationToken) -> Result<(), LaunchError> {
        let jar_path = self
            .game_dir
            .join("versions")
            .join(&self.version.id)
            .join(format!("{}.jar", self.version.id));

        let (sha1, size) = match &self.version.profile {
            Some(meta) => match &meta.downloads {
                Some(dl) => match &dl.client {
                    Some(artifact) => (artifact.sha1.clone(), artifact.size),
                    None => (None, None),
                },
                None => (None, None),
            },
            None => (None, None),
        };

        if jar_path.exists() {
            if crate::integrity::is_valid(&jar_path, sha1.as_deref(), size).await {
                return Ok(());
            }

            fs::remove_file(&jar_path)
                .await
                .map_err(|e| LaunchError::fs("remove_file", jar_path.clone(), e))?;
        }

        let url = self
            .version
            .profile
            .as_ref()
            .and_then(|m| m.downloads.as_ref())
            .and_then(|d| d.client.as_ref())
            .map(|a| a.url.clone())
            .ok_or_else(|| {
                LaunchError::missing_field(
                    "downloads.client.url",
                    format!("version metadata for {}", self.version.id),
                )
            })?;

        let mgr = DownloadManager::new(DownloadConfig::default())
            .map_err(|e| LaunchError::Other(e.to_string()))?;

        let mut task = DownloadTask::new(url, jar_path);
        if let Some(h) = sha1 {
            task = task.with_sha1(h);
        }
        if let Some(s) = size {
            task = task.with_size(s);
        }

        mgr.download_one(task, cancel, std::sync::Arc::new(|_| {}))
            .await
    }

    async fn install_modded_versions(
        &mut self,
        cancel: CancellationToken,
    ) -> Result<(), LaunchError> {
        let version_id = self.version.id.clone();

        if self.version.forge.enabled || self.version.neoforge.enabled {
            self.install_forge_or_neoforge(cancel).await?;
        } else if self.version.fabric.enabled || self.version.quilt.enabled {
            self.install_fabric_or_quilt(cancel, &version_id).await?;
        }
        Ok(())
    }

    async fn install_forge_or_neoforge(
        &mut self,
        cancel: CancellationToken,
    ) -> Result<(), LaunchError> {
        let (installer_path, installer_url, version_path, is_forge) = if self.version.forge.enabled
        {
            (
                self.version
                    .forge
                    .version_path
                    .join(format!("{}-installer.jar", self.version.forge.combined)),
                format!(
                    "https://maven.creeperhost.net/net/minecraftforge/forge/{}-{}/{}-installer.jar",
                    self.version.id, self.version.loader_version, self.version.forge.combined
                ),
                self.version.forge.version_path.clone(),
                true,
            )
        } else {
            (
                self.version
                    .neoforge
                    .version_path
                    .join(format!("{}-installer.jar", self.version.neoforge.combined)),
                format!(
                    "https://maven.neoforged.net/releases/net/neoforged/neoforge/{}/{}-installer.jar",
                    self.version.loader_version, self.version.neoforge.combined
                ),
                self.version.neoforge.version_path.clone(),
                false,
            )
        };

        fs::create_dir_all(&version_path)
            .await
            .map_err(|e| LaunchError::fs("create_dir_all", version_path.clone(), e))?;

        let mgr = DownloadManager::new(DownloadConfig::default())
            .map_err(|e| LaunchError::Other(e.to_string()))?;

        let task = DownloadTask::new(installer_url.clone(), installer_path.clone());
        mgr.download_one(task, cancel.clone(), std::sync::Arc::new(|_| {}))
            .await?;

        let extract_cfg = ExtractionConfig::default();

        if is_forge && self.version.forge.legacy {
            self.extract_legacy_forge(&installer_path, &extract_cfg)
                .await?;
        } else {
            self.extract_modern_forge_or_neoforge(
                &installer_path,
                &version_path,
                is_forge,
                &extract_cfg,
            )
            .await?;
        }

        fs::remove_file(&installer_path)
            .await
            .map_err(|e| LaunchError::fs("remove_file", installer_path, e))?;

        Ok(())
    }

    async fn extract_legacy_forge(
        &mut self,
        installer_path: &std::path::Path,
        cfg: &ExtractionConfig,
    ) -> Result<(), LaunchError> {
        let ip_path = self.version.forge.version_path.join("install_profile.json");

        extract_file(installer_path, "install_profile.json", &ip_path, cfg).await?;

        let raw = fs::read_to_string(&ip_path)
            .await
            .map_err(|e| LaunchError::fs("read", ip_path.clone(), e))?;
        let install_profile: ForgeInstallProfile = serde_json::from_str(&raw)
            .map_err(|e| LaunchError::json("legacy forge install_profile.json", e))?;

        let version_info = install_profile.version_info.clone().ok_or_else(|| {
            LaunchError::missing_field("versionInfo", "legacy forge install_profile.json")
        })?;
        let version_json_path = self
            .version
            .forge
            .version_path
            .join(format!("{}.json", self.version.forge.combined));
        fs::write(
            &version_json_path,
            serde_json::to_string(&version_info)
                .map_err(|e| LaunchError::json("versionInfo serialization", e))?,
        )
        .await
        .map_err(|e| LaunchError::fs("write", version_json_path.clone(), e))?;

        self.version.modded_profile =
            try_load_metadata(&version_json_path, &self.version.forge.combined).await?;

        let file_path = install_profile
            .install
            .as_ref()
            .and_then(|i| i.get("filePath"))
            .and_then(|v| v.as_str())
            .ok_or_else(|| {
                LaunchError::missing_field("install.filePath", "legacy forge install_profile.json")
            })?
            .to_string();

        let universal_jar_path = self
            .version
            .forge
            .version_path
            .join(format!("{}.jar", self.version.forge.combined));
        extract_file(installer_path, &file_path, &universal_jar_path, cfg).await?;

        self.version.forge.install_profile = Some(install_profile);
        Ok(())
    }

    async fn extract_modern_forge_or_neoforge(
        &mut self,
        installer_path: &std::path::Path,
        version_path: &std::path::Path,
        is_forge: bool,
        cfg: &ExtractionConfig,
    ) -> Result<(), LaunchError> {
        let combined = if is_forge {
            self.version.forge.combined.clone()
        } else {
            self.version.neoforge.combined.clone()
        };

        let lzma_path = self.game_dir.join("data").join("client.lzma");
        extract_file(installer_path, "data/client.lzma", &lzma_path, cfg).await?;

        let profile_path = version_path.join(format!("{combined}.json"));
        extract_file(installer_path, "version.json", &profile_path, cfg).await?;

        let install_profile_path = version_path.join("install_profile.json");
        extract_file(
            installer_path,
            "install_profile.json",
            &install_profile_path,
            cfg,
        )
        .await?;

        let modded = try_load_metadata(&profile_path, &combined).await?;
        let install_profile =
            try_load_forge_install_profile(&install_profile_path.to_path_buf()).await?;

        self.version.modded_profile = modded;
        if is_forge {
            self.version.forge.install_profile = install_profile;
        } else {
            self.version.neoforge.install_profile = install_profile;
        }

        Ok(())
    }

    async fn install_fabric_or_quilt(
        &mut self,
        cancel: CancellationToken,
        minecraft_version: &str,
    ) -> Result<(), LaunchError> {
        let (profile_url, profile_path, combined, version_path) = if self.version.fabric.enabled {
            (
                format!(
                    "https://meta.fabricmc.net/v2/versions/loader/{}/{}/profile/json",
                    minecraft_version, self.version.loader_version
                ),
                self.version
                    .fabric
                    .version_path
                    .join(format!("{}.json", self.version.fabric.combined)),
                self.version.fabric.combined.clone(),
                self.version.fabric.version_path.clone(),
            )
        } else {
            (
                format!(
                    "https://meta.quiltmc.org/v3/versions/loader/{}/{}/profile/json",
                    minecraft_version, self.version.loader_version
                ),
                self.version
                    .quilt
                    .version_path
                    .join(format!("{}.json", self.version.quilt.combined)),
                self.version.quilt.combined.clone(),
                self.version.quilt.version_path.clone(),
            )
        };

        if !profile_path.exists() {
            fs::create_dir_all(&version_path)
                .await
                .map_err(|e| LaunchError::fs("create_dir_all", version_path.clone(), e))?;

            let mgr = DownloadManager::new(DownloadConfig::default())
                .map_err(|e| LaunchError::Other(e.to_string()))?;
            let task = DownloadTask::new(profile_url, profile_path.clone());
            mgr.download_one(task, cancel, std::sync::Arc::new(|_| {}))
                .await?;
        }

        self.version.modded_profile = try_load_metadata(&profile_path, &combined).await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_minor_release() {
        assert_eq!(parse_minor("1.20.4").unwrap(), 20);
        assert_eq!(parse_minor("1.8.9").unwrap(), 8);
        assert_eq!(parse_minor("1.21").unwrap(), 21);
    }

    #[test]
    fn parse_minor_snapshot_errors() {
        assert!(parse_minor("24w14a").is_err());
        assert!(parse_minor("b1.7.3").is_err());
    }

    #[test]
    fn parse_patch_with_patch() {
        assert_eq!(parse_patch("1.20.4").unwrap(), 4);
        assert_eq!(parse_patch("1.12.2").unwrap(), 2);
    }

    #[test]
    fn parse_patch_without_patch() {
        assert_eq!(parse_patch("1.20").unwrap(), 0);
    }

    #[test]
    fn parse_patch_with_prerelease_suffix() {
        assert_eq!(parse_patch("1.20.2-rc1").unwrap(), 2);
    }

    #[test]
    fn uses_new_natives_19_and_above() {
        assert!(uses_new_natives("1.19"));
        assert!(uses_new_natives("1.20.4"));
        assert!(uses_new_natives("1.21"));
    }

    #[test]
    fn uses_new_natives_below_19() {
        assert!(!uses_new_natives("1.18.2"));
        assert!(!uses_new_natives("1.12.2"));
        assert!(!uses_new_natives("1.7.10"));
    }

    #[test]
    fn uses_new_natives_snapshot_does_not_panic() {
        assert!(!uses_new_natives("24w14a"));
    }

    #[test]
    fn legacy_forge_detection() {
        assert!(is_legacy_forge("1.12.2", "14.23.5.2847"));

        assert!(!is_legacy_forge("1.12.2", "14.23.5.2848"));

        assert!(is_legacy_forge("1.7.10", "10.13.4.1614"));

        assert!(!is_legacy_forge("1.20.4", "49.0.0.0"));
    }

    #[test]
    fn legacy_forge_snapshot_does_not_panic() {
        let result = is_legacy_forge("24w14a", "49.0.0.0");

        let _ = result;
    }
}
