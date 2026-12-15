use crate::error::LaunchError;
use crate::events::{EventBus, LauncherEvent};
use crate::libraries::maven_to_path;
use crate::mojang::ForgeInstallProfile;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use tokio_util::sync::CancellationToken;

pub(crate) async fn post_process(
    game_dir: &Path,
    java_executable: &Path,
    install_profile: &ForgeInstallProfile,
    event_bus: &EventBus,
    version_id: &str,
    cancel: CancellationToken,
) -> Result<(), LaunchError> {
    let minecraft_version = install_profile.minecraft.as_deref().unwrap_or(version_id);

    let libraries_dir = game_dir.join("libraries");

    let mut fields: HashMap<String, String> = HashMap::new();
    fields.insert("SIDE".into(), "client".into());
    fields.insert(
        "MINECRAFT_JAR".into(),
        game_dir
            .join("versions")
            .join(minecraft_version)
            .join(format!("{minecraft_version}.jar"))
            .to_string_lossy()
            .into_owned(),
    );
    fields.insert("ROOT".into(), game_dir.to_string_lossy().into_owned());
    fields.insert("MINECRAFT_VERSION".into(), minecraft_version.into());
    fields.insert(
        "LIBRARY_DIR".into(),
        libraries_dir.to_string_lossy().into_owned(),
    );

    for (key, entry) in &install_profile.data {
        let client_val = match &entry.client {
            Some(v) => v.as_str(),
            None => continue,
        };

        let resolved = if client_val.starts_with('[') && client_val.ends_with(']') {
            let coord = client_val.trim_start_matches('[').trim_end_matches(']');
            libraries_dir
                .join(maven_to_path(coord))
                .to_string_lossy()
                .into_owned()
        } else if client_val.starts_with('\'') && client_val.ends_with('\'') {
            client_val.trim_matches('\'').to_string()
        } else if client_val.starts_with("/data/") {
            game_dir
                .join(client_val.trim_start_matches('/'))
                .to_string_lossy()
                .into_owned()
        } else {
            client_val.to_string()
        };

        fields.insert(key.clone(), resolved);
    }

    let processors = &install_profile.processors;

    let all_done = processors.iter().all(|proc| {
        if !proc.is_client_side() {
            return true;
        }
        check_outputs(proc.outputs.as_ref(), game_dir, &fields)
    });

    if all_done {
        return Ok(());
    }

    let total = processors.len() as u64;
    event_bus.emit(LauncherEvent::InstallationProgress {
        version: version_id.to_string(),
        phase: "post_processing".into(),
        current: 0,
        total,
        item: String::new(),
    });

    let mut completed: u64 = 0;
    for proc in processors {
        if cancel.is_cancelled() {
            return Err(LaunchError::Cancelled {
                operation: "forge_post_process",
            });
        }

        if !proc.is_client_side() {
            completed += 1;
            continue;
        }

        if check_outputs(proc.outputs.as_ref(), game_dir, &fields) {
            completed += 1;
            continue;
        }

        let jar_path = libraries_dir.join(maven_to_path(&proc.jar));
        let jar_path_clone = jar_path.clone();
        let main_class =
            tokio::task::spawn_blocking(move || read_main_class_from_jar(&jar_path_clone))
                .await
                .map_err(|e| LaunchError::Other(format!("spawn_blocking panicked: {e}")))??;

        let mut cp_entries = proc.classpath.clone();
        cp_entries.push(proc.jar.clone());
        let classpath: Vec<String> = cp_entries
            .iter()
            .map(|coord| {
                libraries_dir
                    .join(maven_to_path(coord))
                    .to_string_lossy()
                    .into_owned()
            })
            .filter(|p| Path::new(p).exists())
            .collect();

        let sep = crate::utils::classpath_separator();
        let cp_str = classpath.join(sep);

        let mut cmd_args: Vec<String> = vec!["-cp".into(), cp_str, main_class.clone()];
        for arg_template in &proc.args {
            let mut arg = substitute_vars(arg_template, &fields);

            if arg.starts_with('[') && arg.ends_with(']') {
                let coord = arg
                    .trim_start_matches('[')
                    .trim_end_matches(']')
                    .to_string();
                arg = libraries_dir
                    .join(maven_to_path(&coord))
                    .to_string_lossy()
                    .into_owned();
            }

            cmd_args.push(arg);
        }

        let mut child = async_process::Command::new(java_executable)
            .args(&cmd_args)
            .current_dir(game_dir)
            .stdout(async_process::Stdio::null())
            .stderr(async_process::Stdio::null())
            .spawn()
            .map_err(|e| LaunchError::ProcessSpawn {
                executable: java_executable.to_path_buf(),
                source: e,
            })?;

        let status = child
            .status()
            .await
            .map_err(|e| LaunchError::ProcessStop { pid: 0, source: e })?;

        if !status.success() {
            return Err(LaunchError::ProcessorFailed {
                processor: proc.jar.clone(),
                exit_code: status.code().unwrap_or(-1),
            });
        }

        if !check_outputs(proc.outputs.as_ref(), game_dir, &fields) {
            return Err(LaunchError::ProcessorOutputInvalid {
                processor: proc.jar.clone(),
            });
        }

        completed += 1;
        event_bus.emit(LauncherEvent::InstallationProgress {
            version: version_id.to_string(),
            phase: "post_processing".into(),
            current: completed,
            total,
            item: main_class,
        });
    }

    Ok(())
}

fn read_main_class_from_jar(jar_path: &Path) -> Result<String, LaunchError> {
    use std::io::BufRead;

    let file = std::fs::File::open(jar_path)
        .map_err(|e| LaunchError::fs("open", jar_path.to_path_buf(), e))?;

    let mut archive = zip::ZipArchive::new(file).map_err(|e| LaunchError::Zip {
        path: jar_path.to_path_buf(),
        source: Box::new(e),
    })?;

    let manifest = archive
        .by_name("META-INF/MANIFEST.MF")
        .map_err(|e| LaunchError::Zip {
            path: jar_path.to_path_buf(),
            source: Box::new(e),
        })?;

    for line in std::io::BufReader::new(manifest).lines() {
        let line = line.map_err(|e| LaunchError::fs("read_line", jar_path.to_path_buf(), e))?;
        if let Some(cls) = line.strip_prefix("Main-Class: ") {
            return Ok(cls.trim().to_string());
        }
    }

    Err(LaunchError::MissingField {
        field: "Main-Class",
        source_description: format!("META-INF/MANIFEST.MF in {}", jar_path.display()),
    })
}

fn check_outputs(
    outputs: Option<&HashMap<String, String>>,
    game_dir: &Path,
    fields: &HashMap<String, String>,
) -> bool {
    let outputs = match outputs {
        Some(o) => o,
        None => return true,
    };

    for (path_template, sha_template) in outputs {
        let path_str = substitute_vars(path_template, fields);

        let path = if Path::new(&path_str).is_absolute() {
            PathBuf::from(&path_str)
        } else {
            game_dir.join("libraries").join(&path_str)
        };

        if !path.exists() {
            return false;
        }

        let expected_sha = substitute_vars(sha_template, fields);
        if expected_sha.len() == 40 {
            match std::fs::read(&path) {
                Ok(data) => {
                    use sha1::Digest;
                    let actual = format!("{:x}", sha1::Sha1::digest(&data));
                    if actual != expected_sha {
                        return false;
                    }
                }
                Err(_) => return false,
            }
        }
    }

    true
}

fn substitute_vars(template: &str, fields: &HashMap<String, String>) -> String {
    let mut result = template.to_string();
    for (key, value) in fields {
        result = result.replace(&format!("{{{key}}}"), value);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn substitute_vars_basic() {
        let mut fields = HashMap::new();
        fields.insert("FOO".into(), "bar".into());
        fields.insert("BAZ".into(), "qux".into());
        assert_eq!(substitute_vars("{FOO} and {BAZ}", &fields), "bar and qux");
    }

    #[test]
    fn substitute_vars_no_match() {
        let fields = HashMap::new();
        assert_eq!(substitute_vars("{UNKNOWN}", &fields), "{UNKNOWN}");
    }

    #[test]
    fn check_outputs_empty_map() {
        let outputs: HashMap<String, String> = HashMap::new();
        let fields = HashMap::new();

        assert!(check_outputs(Some(&outputs), Path::new("/tmp"), &fields));
    }

    #[test]
    fn check_outputs_none() {
        assert!(check_outputs(None, Path::new("/tmp"), &HashMap::new()));
    }

    #[test]
    fn check_outputs_missing_file() {
        let mut outputs = HashMap::new();
        outputs.insert("/nonexistent/path/to/file.jar".into(), "".into());
        assert!(!check_outputs(
            Some(&outputs),
            Path::new("/tmp"),
            &HashMap::new()
        ));
    }
}
