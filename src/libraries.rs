use crate::Launcher;
use crate::download::{DownloadConfig, DownloadManager, DownloadTask};
use crate::error::LaunchError;
use crate::events::LauncherEvent;
use crate::extract::{ExtractionConfig, extract_all};
use crate::integrity::sha1_of_file;
use crate::mojang::{Library, Rule, RuleAction};
use crate::utils::get_os;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::fs;
use tokio_util::sync::CancellationToken;

const CONCURRENT_LIB_DOWNLOADS: usize = 16;

pub(crate) fn maven_to_path(coord: &str) -> String {
    let sep = std::path::MAIN_SEPARATOR_STR;
    let parts: Vec<&str> = coord.split(':').collect();
    if parts.len() < 3 {
        return coord.to_string();
    }

    let group = parts[0].replace('.', sep);
    let artifact = parts[1];
    let version_full = parts[2];

    let (version, ext) = match version_full.find('@') {
        Some(idx) => (&version_full[..idx], &version_full[idx + 1..]),
        None => (version_full, "jar"),
    };

    let classifier = match parts.get(3) {
        Some(c) => {
            let c = match c.find('@') {
                Some(idx) => &c[..idx],
                None => c,
            };
            format!("-{c}")
        }
        None => String::new(),
    };

    let ext = match coord.find('@') {
        Some(idx) => &coord[idx + 1..],
        None => ext,
    };

    format!("{group}{sep}{artifact}{sep}{version}{sep}{artifact}-{version}{classifier}.{ext}")
}

pub(crate) fn evaluate_rules(rules: &[Rule]) -> bool {
    if rules.is_empty() {
        return true;
    }

    let current_os = get_os();
    let mut allowed = false;

    for rule in rules {
        let matches_os = match &rule.os {
            None => true,
            Some(os_rule) => match &os_rule.name {
                None => true,
                Some(name) => name == current_os,
            },
        };

        let matches_features = rule.features.is_none();

        if matches_os && matches_features {
            match rule.action {
                RuleAction::Allow => allowed = true,
                RuleAction::Disallow => allowed = false,
            }
        }
    }

    allowed
}

#[derive(Debug, Clone)]
pub(crate) struct LibraryResolution {
    pub name: String,
    pub url: String,
    pub sha1: Option<String>,
    pub size: Option<u64>,
    pub dest: PathBuf,
}

pub(crate) fn resolve_library(
    lib: &Library,
    libraries_dir: &Path,
    base_url: &str,
) -> Option<LibraryResolution> {
    if !evaluate_rules(&lib.rules) {
        return None;
    }

    let path = match lib
        .downloads
        .as_ref()
        .and_then(|d| d.artifact.as_ref())
        .and_then(|a| a.path.as_deref())
    {
        Some(p) => libraries_dir.join(p.replace('/', std::path::MAIN_SEPARATOR_STR)),
        None => libraries_dir.join(maven_to_path(&lib.name)),
    };

    let url = lib
        .downloads
        .as_ref()
        .and_then(|d| d.artifact.as_ref())
        .map(|a| a.url.clone())
        .filter(|u| !u.is_empty())
        .unwrap_or_else(|| {
            let lib_url = lib.url.as_deref().unwrap_or(base_url);
            format!(
                "{}{}",
                lib_url,
                maven_to_path(&lib.name).replace(std::path::MAIN_SEPARATOR_STR, "/")
            )
        });

    let sha1 = lib
        .downloads
        .as_ref()
        .and_then(|d| d.artifact.as_ref())
        .and_then(|a| a.sha1.clone());

    let size = lib
        .downloads
        .as_ref()
        .and_then(|d| d.artifact.as_ref())
        .and_then(|a| a.size);

    Some(LibraryResolution {
        name: lib.name.clone(),
        url,
        sha1,
        size,
        dest: path,
    })
}

impl Launcher {
    pub async fn install_libraries(
        &mut self,
        cancel: CancellationToken,
    ) -> Result<(), LaunchError> {
        let profile = self
            .version
            .profile
            .as_ref()
            .ok_or_else(|| LaunchError::InstallFailed {
                version: self.version.id.clone(),
                phase: "install_libraries",
                reason: "version must be installed before installing libraries".into(),
            })?;

        let libraries_dir = self.game_dir.join("libraries");
        let natives_dir = self
            .game_dir
            .join("versions")
            .join(format!("{}-natives", &self.version.id));

        let vanilla_libs: Vec<Library> = profile.libraries.clone();
        let modded_libs: Vec<Library> = self
            .version
            .modded_profile
            .as_ref()
            .map(|m| m.libraries.clone())
            .unwrap_or_default();

        let post_process_libs: Vec<Library> = self
            .version
            .forge
            .install_profile
            .as_ref()
            .map(|ip| ip.libraries.clone())
            .or_else(|| {
                self.version
                    .neoforge
                    .install_profile
                    .as_ref()
                    .map(|ip| ip.libraries.clone())
            })
            .unwrap_or_default();

        let (forge_base_url, neoforge_base_url) = (
            "https://maven.creeperhost.net/",
            "https://maven.neoforged.net/releases/",
        );

        let modded_base_url = if self.version.forge.enabled {
            forge_base_url
        } else if self.version.neoforge.enabled {
            neoforge_base_url
        } else if self.version.fabric.enabled {
            "https://maven.fabricmc.net/"
        } else if self.version.quilt.enabled {
            "https://maven.quiltmc.org/repository/release/"
        } else {
            "https://libraries.minecraft.net/"
        };

        let post_base_url = if self.version.neoforge.enabled {
            neoforge_base_url
        } else {
            forge_base_url
        };

        let tasks = build_download_tasks(
            &vanilla_libs,
            &modded_libs,
            &post_process_libs,
            &libraries_dir,
            "https://libraries.minecraft.net/",
            modded_base_url,
            post_base_url,
        );

        let total = tasks.len() as u64;
        self.emit_event(LauncherEvent::InstallationProgress {
            version: self.version.id.clone(),
            phase: "downloading_libraries".into(),
            current: 0,
            total,
            item: String::new(),
        });

        if !tasks.is_empty() {
            let event_bus = self.event_bus.clone();
            let version_id = self.version.id.clone();
            let counter = Arc::new(std::sync::atomic::AtomicU64::new(0));
            let cnt = Arc::clone(&counter);

            let mgr = DownloadManager::new(DownloadConfig {
                max_concurrent: CONCURRENT_LIB_DOWNLOADS,
                ..Default::default()
            })
            .map_err(|e| LaunchError::Other(e.to_string()))?;

            mgr.download_all(tasks, cancel.clone(), move |progress| {
                let current = cnt.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
                event_bus.emit(LauncherEvent::InstallationProgress {
                    version: version_id.clone(),
                    phase: "downloading_libraries".into(),
                    current,
                    total,
                    item: progress.dest.to_string_lossy().into_owned(),
                });
            })
            .await?;
        }

        let needs_post = (self.version.forge.enabled && !self.version.forge.legacy)
            || self.version.neoforge.enabled;
        if needs_post {
            let install_profile = self
                .version
                .forge
                .install_profile
                .as_ref()
                .or(self.version.neoforge.install_profile.as_ref())
                .ok_or_else(|| LaunchError::InstallFailed {
                    version: self.version.id.clone(),
                    phase: "post_processing",
                    reason: "install_profile.json not loaded".into(),
                })?
                .clone();

            crate::forge::post_process(
                &self.game_dir,
                &self.java_executable,
                &install_profile,
                &self.event_bus,
                &self.version.id,
                cancel.clone(),
            )
            .await?;
        }

        let all_libs: Vec<Library> = vanilla_libs
            .iter()
            .chain(modded_libs.iter())
            .cloned()
            .collect();

        extract_native_libraries(&all_libs, &natives_dir, cancel).await?;

        Ok(())
    }

    pub(crate) fn get_classpath(&self) -> Vec<String> {
        let libraries_dir = self.game_dir.join("libraries");
        let mut classpath: Vec<String> = Vec::new();

        let all_libs: Vec<&Library> = self
            .version
            .profile
            .as_ref()
            .map(|p| p.libraries.iter().collect())
            .unwrap_or_default();
        let modded_libs: Vec<&Library> = self
            .version
            .modded_profile
            .as_ref()
            .map(|p| p.libraries.iter().collect())
            .unwrap_or_default();

        for lib in all_libs.iter().chain(modded_libs.iter()) {
            if !evaluate_rules(&lib.rules) {
                continue;
            }
            let path = match lib
                .downloads
                .as_ref()
                .and_then(|d| d.artifact.as_ref())
                .and_then(|a| a.path.as_deref())
            {
                Some(p) => libraries_dir.join(p.replace('/', std::path::MAIN_SEPARATOR_STR)),
                None => libraries_dir.join(maven_to_path(&lib.name)),
            };

            let path_str = path.to_string_lossy().into_owned();
            if path.exists() && !classpath.contains(&path_str) {
                classpath.push(path_str);
            }
        }

        classpath
    }
}

fn build_download_tasks(
    vanilla: &[Library],
    modded: &[Library],
    post_processing: &[Library],
    libraries_dir: &Path,
    vanilla_base: &str,
    modded_base: &str,
    post_base: &str,
) -> Vec<DownloadTask> {
    let mut seen_paths: std::collections::HashSet<PathBuf> = std::collections::HashSet::new();
    let mut tasks: Vec<DownloadTask> = Vec::new();

    let groups: &[(&[Library], &str)] = &[
        (vanilla, vanilla_base),
        (modded, modded_base),
        (post_processing, post_base),
    ];

    for (libs, base_url) in groups {
        for lib in *libs {
            let Some(res) = resolve_library(lib, libraries_dir, base_url) else {
                continue;
            };

            if seen_paths.contains(&res.dest) {
                continue;
            }
            seen_paths.insert(res.dest.clone());

            if res.dest.exists() {
                if res.sha1.is_none() {
                    continue;
                }

                if let Some(ref sha1) = res.sha1 {
                    if sha1.len() == 40 {
                        if let Some(size) = res.size {
                            if let Ok(meta) = std::fs::metadata(&res.dest) {
                                if meta.len() == size {
                                    continue;
                                }
                            }
                        }
                    }
                }
            }

            let mut task = DownloadTask::new(res.url.clone(), res.dest.clone());
            if let Some(sha1) = res.sha1 {
                task = task.with_sha1(sha1);
            }
            if let Some(size) = res.size {
                task = task.with_size(size);
            }
            tasks.push(task);
        }
    }

    tasks
}

async fn extract_native_libraries(
    libraries: &[Library],
    natives_dir: &Path,
    cancel: CancellationToken,
) -> Result<(), LaunchError> {
    let current_os = get_os();
    let cfg = ExtractionConfig::default();

    let manifest_path = natives_dir.join("natives.json");
    let mut manifest: serde_json::Map<String, serde_json::Value> = if manifest_path.exists() {
        let raw = fs::read_to_string(&manifest_path)
            .await
            .map_err(|e| LaunchError::fs("read", manifest_path.clone(), e))?;
        serde_json::from_str(&raw).unwrap_or_default()
    } else {
        serde_json::Map::new()
    };

    for lib in libraries {
        if cancel.is_cancelled() {
            return Err(LaunchError::Cancelled {
                operation: "extract_natives",
            });
        }

        let downloads = match &lib.downloads {
            Some(d) => d,
            None => continue,
        };
        let classifiers = match &downloads.classifiers {
            Some(c) => c,
            None => continue,
        };

        let native_key = format!("natives-{current_os}");
        let native_artifact = match classifiers.get(&native_key) {
            Some(a) => a,
            None => continue,
        };

        let name_parts: Vec<&str> = lib.name.split(':').collect();
        if name_parts.len() < 3 {
            continue;
        }
        let artifact = name_parts[1];
        let version = name_parts[2];

        let os_short = current_os.replace("windows", "win").replace("linux", "nix");
        let jar_path = natives_dir.join(format!("{artifact}-{version}-natives-{os_short}.jar"));

        if let Some(recorded) = manifest.get(&lib.name) {
            if let Some(arr) = recorded.as_array() {
                let mut ok = true;
                for entry in arr {
                    let entry_path = entry.get("path").and_then(|v| v.as_str()).unwrap_or("");
                    let entry_hash = entry.get("hash").and_then(|v| v.as_str()).unwrap_or("");
                    let p = Path::new(entry_path);
                    if !p.exists() {
                        ok = false;
                        break;
                    }
                    if entry_hash.len() == 40 {
                        match sha1_of_file(p).await {
                            Ok(actual) if actual != entry_hash => {
                                ok = false;
                                let _ = fs::remove_file(p).await;
                                break;
                            }
                            _ => {}
                        }
                    }
                }
                if ok {
                    continue;
                }
            }
        }

        let mgr = DownloadManager::new(DownloadConfig::default())
            .map_err(|e| LaunchError::Other(e.to_string()))?;

        fs::create_dir_all(natives_dir)
            .await
            .map_err(|e| LaunchError::fs("create_dir_all", natives_dir.to_path_buf(), e))?;

        let mut task = DownloadTask::new(native_artifact.url.clone(), jar_path.clone());
        if let Some(ref sha1) = native_artifact.sha1 {
            task = task.with_sha1(sha1.clone());
        }
        mgr.download_one(task, cancel.clone(), Arc::new(|_| {}))
            .await?;

        let extracted = extract_all(&jar_path, natives_dir, &cfg).await?;

        let _ = fs::remove_file(&jar_path).await;

        let mut entry_records: Vec<serde_json::Value> = Vec::new();
        for (_, path) in &extracted {
            if let Ok(hash) = sha1_of_file(path).await {
                entry_records.push(serde_json::json!({
                    "path": path.to_string_lossy(),
                    "hash": hash,
                }));
            }
        }
        manifest.insert(lib.name.clone(), serde_json::Value::Array(entry_records));
    }

    if !manifest.is_empty() {
        fs::create_dir_all(natives_dir)
            .await
            .map_err(|e| LaunchError::fs("create_dir_all", natives_dir.to_path_buf(), e))?;
        fs::write(
            &manifest_path,
            serde_json::to_string_pretty(&manifest)
                .map_err(|e| LaunchError::json("natives manifest", e))?,
        )
        .await
        .map_err(|e| LaunchError::fs("write", manifest_path.clone(), e))?;
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::utils::classpath_separator;

    #[test]
    fn maven_to_path_basic() {
        let p = maven_to_path("com.google.code.gson:gson:2.10.1");
        assert!(p.contains("com"));
        assert!(p.contains("gson"));
        assert!(p.contains("2.10.1"));
        assert!(p.ends_with("gson-2.10.1.jar"));
    }

    #[test]
    fn maven_to_path_with_classifier() {
        let p = maven_to_path("org.lwjgl:lwjgl:3.3.1:natives-windows");
        assert!(p.contains("natives-windows"));
        assert!(p.ends_with("lwjgl-3.3.1-natives-windows.jar"));
    }

    #[test]
    fn maven_to_path_with_extension() {
        let p = maven_to_path("some.group:artifact:1.0@zip");
        assert!(p.ends_with(".zip"));
    }

    #[test]
    fn evaluate_rules_no_rules() {
        assert!(evaluate_rules(&[]));
    }

    #[test]
    fn evaluate_rules_allow_all() {
        let rules = vec![Rule {
            action: RuleAction::Allow,
            os: None,
            features: None,
        }];
        assert!(evaluate_rules(&rules));
    }

    #[test]
    fn evaluate_rules_disallow_other_os() {
        let other_os = match get_os() {
            "windows" => "linux",
            _ => "windows",
        };
        let rules = vec![Rule {
            action: RuleAction::Disallow,
            os: Some(crate::mojang::OsRule {
                name: Some(other_os.into()),
                version: None,
                arch: None,
            }),
            features: None,
        }];

        assert!(!evaluate_rules(&rules));
    }

    #[test]
    fn evaluate_rules_disallow_current_os() {
        let current = get_os().to_string();
        let rules = vec![
            Rule {
                action: RuleAction::Allow,
                os: None,
                features: None,
            },
            Rule {
                action: RuleAction::Disallow,
                os: Some(crate::mojang::OsRule {
                    name: Some(current),
                    version: None,
                    arch: None,
                }),
                features: None,
            },
        ];
        assert!(!evaluate_rules(&rules));
    }

    #[test]
    fn classpath_separator_known() {
        let sep = classpath_separator();
        assert!(sep == ":" || sep == ";");
    }
}
