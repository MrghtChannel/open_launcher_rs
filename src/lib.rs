use std::{
    collections::HashMap,
    error::Error,
    path::PathBuf,
    process::{Child, Command},
};

use tokio::{fs, sync::broadcast};

pub mod auth;
pub mod authlib_injector;
pub mod instances;
pub mod version;

mod assets;
mod events;
mod forge;
mod libraries;
mod utils;

pub struct Launcher {
    game_dir: PathBuf,
    game_dir_str: String,
    java_executable: PathBuf,
    version: version::InternalVersion,
    args: Vec<String>,
    game_args: Vec<String>,
    auth: auth::Auth,
    features: HashMap<String, String>,
    progress: events::Progress,
    progress_sender: broadcast::Sender<events::Progress>,
    progress_receiver: broadcast::Receiver<events::Progress>,
    authlib_injector_jvm_arg: Option<String>,
}

fn process_jvm_args(args: &mut Vec<String>, jvm_args: serde_json::Value) {
    if let Some(jvm_args) = jvm_args.as_array() {
        for jarg in jvm_args {
            if let Some(jarg) = jarg.as_str() {
                arg(args, jarg, true);
            } else {
                let jarg = jarg.as_object().unwrap();
                let rules = jarg.get("rules");
                if !jarg.contains_key("value") {
                    continue;
                }
                let value = jarg.get("value").unwrap();

                if rules.is_none() {
                    if value.is_string() {
                        arg(args, value.as_str().unwrap(), true);
                    } else {
                        for value in value.as_array().unwrap() {
                            arg(args, value.as_str().unwrap(), true);
                        }
                    }
                } else {
                    let mut allowed = false;
                    for rule in rules.unwrap().as_array().unwrap() {
                        let rule = rule.as_object().unwrap();
                        let action = rule["action"].as_str().unwrap();
                        let os = rule.get("os");

                        if action == "allow" {
                            if os.is_none() {
                                allowed = true;
                            } else {
                                let os = os.unwrap().as_object().unwrap();
                                if !os.contains_key("name") {
                                    allowed = true;
                                } else {
                                    let name = os.get("name").unwrap().as_str().unwrap();
                                    if name == utils::get_os() {
                                        allowed = true;
                                    }
                                }
                            }
                        } else if action == "disallow" {
                            if os.is_none() {
                                allowed = false;
                            } else {
                                let os = os.unwrap().as_object().unwrap();
                                let name = os.get("name").unwrap().as_str().unwrap();
                                if name == utils::get_os() {
                                    allowed = false;
                                }
                            }
                        }
                    }

                    if allowed {
                        if value.is_string() {
                            arg(args, value.as_str().unwrap(), true);
                        } else {
                            for value in value.as_array().unwrap() {
                                arg(args, value.as_str().unwrap(), true);
                            }
                        }
                    }
                }
            }
        }
    } else {
        arg(args, "-cp", true);
        arg(args, "${classpath}", true);
    }
}

fn process_game_args(
    args: &mut Vec<String>,
    game_args: serde_json::Value,
    features: HashMap<String, String>,
) {
    if let Some(game_args) = game_args.as_array() {
        for garg in game_args {
            if let Some(garg) = garg.as_str() {
                arg(args, garg, false);
            } else {
                let garg = garg.as_object().unwrap();
                let rules = garg.get("rules");
                let value = garg.get("value").unwrap();

                if rules.is_none() {
                    if value.is_string() {
                        arg(args, value.as_str().unwrap(), false);
                    } else {
                        for value in value.as_array().unwrap() {
                            arg(args, value.as_str().unwrap(), false);
                        }
                    }
                } else {
                    let mut allowed = false;
                    for rule in rules.unwrap().as_array().unwrap() {
                        let rule = rule.as_object().unwrap();
                        let action = rule["action"].as_str().unwrap();
                        let cond_features = rule.get("features");
                        let os = rule.get("os");

                        if action == "allow" {
                            if !cond_features.is_none() {
                                let cond_features = cond_features.unwrap().as_object().unwrap();
                                let mut passed = true;
                                for (key, value) in cond_features {
                                    if features.contains_key(key) {
                                        if &features[key]
                                            != serde_json::to_string(value).unwrap().as_str()
                                        {
                                            passed = false;
                                        }
                                    } else {
                                        passed = false;
                                    }
                                }
                                if passed {
                                    allowed = true;
                                }
                            } else if os.is_none() {
                                allowed = true;
                            } else if !os.is_none() {
                                let os = os.unwrap().as_object().unwrap();
                                let name = os.get("name").unwrap().as_str().unwrap();
                                if name == utils::get_os() {
                                    allowed = true;
                                }
                            } else {
                                allowed = true;
                            }
                        } else if action == "disallow" {
                            if os.is_none() {
                                allowed = false;
                            } else {
                                let os = os.unwrap().as_object().unwrap();
                                let name = os.get("name").unwrap().as_str().unwrap();
                                if name == utils::get_os() {
                                    allowed = false;
                                }
                            }
                        }
                    }

                    if allowed {
                        if value.is_string() {
                            arg(args, value.as_str().unwrap(), false);
                        } else {
                            for value in value.as_array().unwrap() {
                                arg(args, value.as_str().unwrap(), false);
                            }
                        }
                    }
                }
            }
        }
    }
}

fn process_legacy_game_args(args: &mut Vec<String>, game_args: String) {
    let game_args = game_args.split(' ').collect::<Vec<&str>>();
    for garg in game_args {
        arg(args, garg, false);
    }
}

fn arg(args: &mut Vec<String>, arg: &str, ignore_checks: bool) {
    if ignore_checks {
        args.push(arg.trim().to_string());
    } else {
        for arg in arg.split(' ') {
            if !args.clone().contains(&arg.trim().to_string()) {
                args.push(arg.trim().to_string());
            }
        }
    }
}

impl Launcher {
    pub async fn new(game_dir: &str, java_executable: &str, version: version::Version) -> Self {
        let game_dir = game_dir.replace("/", std::path::MAIN_SEPARATOR_STR);
        let game_dir = std::path::Path::new(&game_dir);
        fs::create_dir_all(&game_dir).await.unwrap();

        let java_executable = java_executable.replace("/", std::path::MAIN_SEPARATOR_STR);
        let java_executable = std::path::Path::new(&java_executable);

        let (progress_sender, progress_receiver) = broadcast::channel(16);

        Launcher {
            game_dir: game_dir.to_path_buf(),
            game_dir_str: game_dir.to_str().unwrap().to_string(),
            java_executable: java_executable.to_path_buf(),
            version: version::InternalVersion::new(
                game_dir.to_path_buf(),
                version.minecraft_version,
                version.loader.unwrap_or("vanilla".to_string()),
                version.loader_version.unwrap_or("".to_string()),
            )
            .await,
            args: Vec::new(),
            game_args: Vec::new(),
            auth: auth::Auth::default(),
            features: HashMap::new(),
            progress: events::Progress {
                task: "".to_string(),
                file: "".to_string(),
                current: 0,
                total: 0,
            },
            progress_sender,
            progress_receiver,
            authlib_injector_jvm_arg: None,
        }
    }

    pub fn set_java_executable(&mut self, java_executable: impl AsRef<std::path::Path>) {
        self.java_executable = java_executable.as_ref().to_path_buf();
    }

    pub fn jvm_arg(&mut self, arg: &str) {
        self.args.push(arg.to_string());
    }

    pub fn arg(&mut self, arg: &str) {
        self.game_args.push(arg.to_string());
    }

    pub fn auth(&mut self, auth: auth::Auth) {
        self.auth = auth;
    }

    pub fn demo_user(&mut self, demo_user: bool) {
        self.features
            .insert("is_demo_user".to_string(), demo_user.to_string());
    }

    pub fn custom_resolution(&mut self, width: i32, height: i32) {
        self.features
            .insert("has_custom_resolution".to_string(), "true".to_string());
        self.features
            .insert("resolution_width".to_string(), width.to_string());
        self.features
            .insert("resolution_height".to_string(), height.to_string());
    }

    pub fn fullscreen(&mut self, fullscreen: bool) {
        self.features
            .insert("fullscreen".to_string(), fullscreen.to_string());
    }

    pub fn quick_play(&mut self, quick_play: &str, value: &str) {
        if quick_play == "path" {
            self.features
                .insert("has_quick_plays_support".to_string(), "true".to_string());
            self.features
                .insert("quickPlayPath".to_string(), value.to_string());
        } else if quick_play == "singleplayer" {
            self.features
                .insert("is_quick_play_singleplayer".to_string(), "true".to_string());
            self.features
                .insert("quickPlaySingleplayer".to_string(), value.to_string());
        } else if quick_play == "multiplayer" {
            self.features
                .insert("is_quick_play_multiplayer".to_string(), "true".to_string());
            self.features
                .insert("quickPlayMultiplayer".to_string(), value.to_string());
        } else if quick_play == "realms" {
            self.features
                .insert("is_quick_play_realms".to_string(), "true".to_string());
            self.features
                .insert("quickPlayRealms".to_string(), value.to_string());
        }
    }

    pub async fn enable_authlib_injector(
        &mut self,
        config: authlib_injector::AuthlibInjectorConfig,
    ) -> Result<(), authlib_injector::AuthlibInjectorError> {
        let jar_path = authlib_injector::ensure_latest(&config).await?;
        let jvm_args = authlib_injector::javaagent_args(&jar_path, &config.auth_server);
        self.authlib_injector_jvm_arg = Some(jvm_args.into_iter().next().unwrap());
        Ok(())
    }

    pub fn command(&mut self) -> Result<Command, Box<dyn Error + Send + Sync>> {
        if self.version.profile.is_null() {
            return Err("Please install a version before launching".into());
        }

        let mut args: Vec<String> = Vec::new();
        if let Some(ref agent_arg) = self.authlib_injector_jvm_arg {
            args.push(agent_arg.clone());
        }
        args.extend(self.args.iter().cloned());

        let classpath_separator = match std::env::consts::OS {
            "windows" => ";",
            _ => ":",
        };

        let mut classpath = self.get_classpath();
        classpath.push(
            self.game_dir
                .join("versions")
                .join(&self.version.id)
                .join(&format!("{}.jar", self.version.id))
                .to_str()
                .unwrap()
                .to_string(),
        );

        if self.version.forge.enabled {
            let universal_jar_path = self
                .version
                .forge
                .version_path
                .join(format!("{}.jar", self.version.forge.combined));
            if universal_jar_path.exists() {
                classpath.push(universal_jar_path.to_str().unwrap().to_string());
            }
        } else if self.version.neoforge.enabled {
            let universal_jar_path = self
                .version
                .neoforge
                .version_path
                .join(format!("{}.jar", self.version.neoforge.combined));
            if universal_jar_path.exists() {
                classpath.push(universal_jar_path.to_str().unwrap().to_string());
            }
        }

        process_jvm_args(&mut args, self.version.profile["arguments"]["jvm"].clone());
        if self.version.modded_profile.is_object()
            && self
                .version
                .modded_profile
                .as_object()
                .unwrap()
                .contains_key("arguments")
        {
            process_jvm_args(
                &mut args,
                self.version.modded_profile["arguments"]["jvm"].clone(),
            );
        }

        arg(&mut args, "-XX:-UseAdaptiveSizePolicy", false);
        arg(&mut args, "-XX:-OmitStackTraceInFastThrow", false);
        arg(&mut args, "-Dfml.ignoreInvalidMinecraftCertificates=true", false);
        arg(&mut args, "-Dfml.ignorePatchDiscrepancies=true", false);
        arg(&mut args, &format!("-Djava.library.path=${{natives_directory}}"), false);

        if self.version.modded_profile.is_object() {
            arg(
                &mut args,
                self.version.modded_profile["mainClass"].as_str().unwrap(),
                false,
            );
        } else {
            arg(
                &mut args,
                self.version.profile["mainClass"].as_str().unwrap(),
                false,
            );
        }

        for garg in self.game_args.clone() {
            arg(&mut args, garg.as_str(), false);
        }

        if self
            .version
            .profile
            .as_object()
            .unwrap()
            .contains_key("minecraftArguments")
        {
            if self.version.modded_profile.is_object()
                && self
                    .version
                    .modded_profile
                    .as_object()
                    .unwrap()
                    .contains_key("minecraftArguments")
            {
                process_legacy_game_args(
                    &mut args,
                    self.version.modded_profile["minecraftArguments"]
                        .as_str()
                        .unwrap()
                        .to_string(),
                );
            } else {
                process_legacy_game_args(
                    &mut args,
                    self.version.profile["minecraftArguments"]
                        .as_str()
                        .unwrap()
                        .to_string(),
                );
            }
        } else {
            process_game_args(
                &mut args,
                self.version.profile["arguments"]["game"].clone(),
                self.features.clone(),
            );

            if self.version.modded_profile.is_object()
                && self
                    .version
                    .modded_profile
                    .as_object()
                    .unwrap()
                    .contains_key("arguments")
            {
                process_game_args(
                    &mut args,
                    self.version.modded_profile["arguments"]["game"].clone(),
                    self.features.clone(),
                );
            }
        }

        let mut fields = self.features.clone();
        fields.insert("classpath".to_string(), classpath.join(classpath_separator));
        fields.insert("classpath_separator".to_string(), classpath_separator.to_string());
        fields.insert(
            "natives_directory".to_string(),
            if self.version.id.split('.').collect::<Vec<&str>>()[1]
                .parse::<i32>()
                .unwrap()
                >= 19
            {
                self.game_dir.to_str().unwrap().to_string()
            } else {
                self.game_dir
                    .join("versions")
                    .join(format!("{}-natives", self.version.id))
                    .to_str()
                    .unwrap()
                    .to_string()
            },
        );
        fields.insert(
            "library_directory".to_string(),
            self.game_dir.clone().join("libraries").to_str().unwrap().to_string(),
        );
        fields.insert("launcher_name".to_string(), "open_launcher".to_string());
        fields.insert(
            "launcher_version".to_string(),
            self.version.profile["minimumLauncherVersion"]
                .as_str()
                .unwrap_or(env!("CARGO_PKG_VERSION"))
                .to_string(),
        );
        fields.insert("auth_player_name".to_string(), self.auth.username.clone());
        fields.insert("version_name".to_string(), self.version.id.clone());
        fields.insert("game_directory".to_string(), self.game_dir_str.clone());
        fields.insert(
            "assets_root".to_string(),
            self.game_dir.join("assets").to_str().unwrap().to_string(),
        );
        fields.insert(
            "assets_index_name".to_string(),
            self.version.profile["assets"].as_str().unwrap().to_string(),
        );
        fields.insert("auth_uuid".to_string(), self.auth.uuid.clone());
        fields.insert("auth_access_token".to_string(), self.auth.access_token.clone());
        fields.insert("user_type".to_string(), self.auth.user_type.clone());
        fields.insert(
            "version_type".to_string(),
            self.version.profile["type"].as_str().unwrap().to_string(),
        );
        fields.insert("user_properties".to_string(), self.auth.user_properties.clone());
        fields.insert(
            "game_assets".to_string(),
            if self.version.profile["assets"] == "legacy"
                || self.version.profile["assets"] == "pre-1.6"
            {
                self.game_dir.join("resources").to_str().unwrap().to_string()
            } else {
                self.game_dir.join("assets").to_str().unwrap().to_string()
            },
        );
        fields.insert("auth_session".to_string(), self.auth.access_token.clone());
        fields.insert("clientid".to_string(), "0".to_string());
        fields.insert("auth_xuid".to_string(), "0".to_string());

        let mut final_args = vec![];
        for arg in args {
            let mut arg = arg.clone();
            for (key, value) in &fields {
                arg = arg.replace(&format!("${{{}}}", key), value.as_str());
            }
            final_args.push(arg);
        }

        if self.features.contains_key("is_demo_user") && self.features["is_demo_user"] == "true" {
            arg(&mut final_args, "--demo", false);
        }
        if self.features.contains_key("has_custom_resolution") {
            arg(
                &mut final_args,
                &format!(
                    "--width {} --height {}",
                    self.features["resolution_width"], self.features["resolution_height"]
                ),
                false,
            );
        }
        if self.features.contains_key("fullscreen") && self.features["fullscreen"] == "true" {
            arg(&mut final_args, "--fullscreen", false);
        }
        if self.features.contains_key("has_quick_plays_support") {
            arg(
                &mut final_args,
                &format!("--quickPlayPath {}", self.features["quickPlayPath"]),
                false,
            );
        }
        if self.features.contains_key("is_quick_play_singleplayer") {
            arg(
                &mut final_args,
                &format!("--quickPlaySingleplayer {}", self.features["quickPlaySingleplayer"]),
                false,
            );
        }
        if self.features.contains_key("is_quick_play_multiplayer") {
            arg(
                &mut final_args,
                &format!("--quickPlayMultiplayer {}", self.features["quickPlayMultiplayer"]),
                false,
            );
        }
        if self.features.contains_key("is_quick_play_realms") {
            arg(
                &mut final_args,
                &format!("--quickPlayRealms {}", self.features["quickPlayRealms"]),
                false,
            );
        }

        let mut command = Command::new(&self.java_executable);
        command.args(final_args);
        command.current_dir(self.game_dir.clone());

        Ok(command)
    }

    pub fn launch(&mut self) -> Result<Child, Box<dyn Error + Send + Sync>> {
        let mut command: Command = self.command()?;
        Ok(command.spawn().unwrap())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_test_launcher(tmp_dir: &std::path::Path) -> Launcher {
        use tokio::sync::broadcast;

        let (progress_sender, progress_receiver) = broadcast::channel(16);

        let profile = serde_json::json!({
            "id": "1.20.2",
            "type": "release",
            "assets": "17",
            "mainClass": "net.minecraft.client.main.Main",
            "minimumLauncherVersion": "21",
            "arguments": {
                "jvm": [],
                "game": []
            },
            "libraries": []
        });

        Launcher {
            game_dir: tmp_dir.to_path_buf(),
            game_dir_str: tmp_dir.to_str().unwrap().to_string(),
            java_executable: PathBuf::from("java"),
            version: version::InternalVersion {
                id: "1.20.2".to_string(),
                loader_version: "".to_string(),
                profile,
                modded_profile: serde_json::Value::Null,
                forge: version::ForgeVersion {
                    enabled: false,
                    combined: "".to_string(),
                    version_path: PathBuf::new(),
                    install_profile: serde_json::Value::Null,
                    legacy: false,
                },
                neoforge: version::NeoForgeVersion {
                    enabled: false,
                    combined: "".to_string(),
                    version_path: PathBuf::new(),
                },
                fabric: version::FabricVersion {
                    enabled: false,
                    combined: "".to_string(),
                    version_path: PathBuf::new(),
                },
                quilt: version::QuiltVersion {
                    enabled: false,
                    combined: "".to_string(),
                    version_path: PathBuf::new(),
                },
            },
            args: Vec::new(),
            game_args: Vec::new(),
            auth: auth::Auth::default(),
            features: HashMap::new(),
            progress: events::Progress {
                task: "".to_string(),
                file: "".to_string(),
                current: 0,
                total: 0,
            },
            progress_sender,
            progress_receiver,
            authlib_injector_jvm_arg: None,
        }
    }

    #[test]
    fn test_no_javaagent_without_authlib_injector() {
        let dir = tempfile::tempdir().unwrap();
        let mut launcher = make_test_launcher(dir.path());

        let cmd = launcher.command().unwrap();
        let args: Vec<_> = cmd.get_args().collect();
        let has_agent = args.iter().any(|a| a.to_string_lossy().starts_with("-javaagent:"));
        assert!(!has_agent);
    }

    #[test]
    fn test_javaagent_is_first_jvm_arg() {
        let dir = tempfile::tempdir().unwrap();
        let mut launcher = make_test_launcher(dir.path());

        let fake_agent = "-javaagent:/opt/launcher/authlib-injector-1.2.8.jar=https://auth.example.com";
        launcher.authlib_injector_jvm_arg = Some(fake_agent.to_string());
        launcher.jvm_arg("-Xmx2G");

        let cmd = launcher.command().unwrap();
        let args: Vec<String> = cmd
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();

        assert_eq!(args[0], fake_agent);
        assert!(args.contains(&"-Xmx2G".to_string()));
    }

    #[test]
    fn test_auth_unchanged_after_injector_setup() {
        let dir = tempfile::tempdir().unwrap();
        let mut launcher = make_test_launcher(dir.path());

        let custom_auth = auth::Auth::new(
            "mojang".to_string(),
            "{}".to_string(),
            "TestPlayer".to_string(),
            "test-uuid-1234".to_string(),
            "test-token-5678".to_string(),
        );
        launcher.auth(custom_auth);

        launcher.authlib_injector_jvm_arg = Some(
            "-javaagent:/opt/authlib-injector.jar=https://auth.example.com".to_string(),
        );

        assert_eq!(launcher.auth.username, "TestPlayer");
        assert_eq!(launcher.auth.uuid, "test-uuid-1234");
        assert_eq!(launcher.auth.access_token, "test-token-5678");
    }

    #[test]
    fn test_double_enable_replaces_not_duplicates() {
        let dir = tempfile::tempdir().unwrap();
        let mut launcher = make_test_launcher(dir.path());

        launcher.authlib_injector_jvm_arg =
            Some("-javaagent:/path/v1.jar=https://auth1.example.com".to_string());
        launcher.authlib_injector_jvm_arg =
            Some("-javaagent:/path/v2.jar=https://auth2.example.com".to_string());

        let cmd = launcher.command().unwrap();
        let agent_args: Vec<_> = cmd
            .get_args()
            .filter(|a| a.to_string_lossy().starts_with("-javaagent:"))
            .collect();

        assert_eq!(agent_args.len(), 1);
        assert!(agent_args[0].to_string_lossy().contains("v2.jar"));
    }
}
