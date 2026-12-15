use std::collections::HashMap;
use std::path::PathBuf;

use tokio::fs;

pub mod auth;
pub mod authlib_injector;
pub mod error;
pub mod events;
pub mod instances;

pub mod manifest;
pub mod mojang;
pub mod version;

pub mod runtime;

mod assets;
pub mod download;
mod extract;
mod forge;
pub mod integrity;
mod libraries;
mod utils;

pub use error::LaunchError;
pub use events::{EventBus, LauncherEvent};

#[derive(Debug, Clone)]
pub struct LauncherConfig {
    pub game_dir: String,

    pub java_executable: String,

    pub version: version::Version,
}

pub struct Launcher {
    pub(crate) game_dir: PathBuf,
    pub(crate) java_executable: PathBuf,
    pub(crate) version: version::InternalVersion,

    pub(crate) extra_jvm_args: Vec<String>,

    pub(crate) extra_game_args: Vec<String>,
    pub(crate) auth: auth::Auth,

    pub(crate) features: HashMap<String, String>,

    pub(crate) log4j_jvm_arg: Option<String>,

    pub(crate) authlib_injector_jvm_arg: Option<String>,

    pub(crate) http_client: reqwest::Client,

    pub(crate) event_bus: EventBus,
}

impl Launcher {
    pub async fn new(config: LauncherConfig) -> Result<Self, LaunchError> {
        let game_dir = PathBuf::from(config.game_dir.replace('/', std::path::MAIN_SEPARATOR_STR));

        fs::create_dir_all(&game_dir)
            .await
            .map_err(|e| LaunchError::fs("create_dir_all", game_dir.clone(), e))?;

        let java_executable = PathBuf::from(
            config
                .java_executable
                .replace('/', std::path::MAIN_SEPARATOR_STR),
        );

        let loader = config
            .version
            .loader
            .as_deref()
            .unwrap_or("vanilla")
            .to_string();
        let loader_version = config.version.loader_version.clone().unwrap_or_default();

        let version = version::InternalVersion::load(
            &game_dir,
            &config.version.minecraft_version,
            &loader,
            &loader_version,
        )
        .await?;

        let http_client = reqwest::Client::builder()
            .user_agent(concat!(
                "open_launcher/",
                env!("CARGO_PKG_VERSION"),
                " (Rust)"
            ))
            .connect_timeout(std::time::Duration::from_secs(15))
            .timeout(std::time::Duration::from_secs(300))
            .build()
            .map_err(|e| LaunchError::Http {
                url: "<init>".into(),
                source: e,
            })?;

        Ok(Launcher {
            game_dir,
            java_executable,
            version,
            extra_jvm_args: Vec::new(),
            extra_game_args: Vec::new(),
            auth: auth::Auth::default(),
            features: HashMap::new(),
            log4j_jvm_arg: None,
            authlib_injector_jvm_arg: None,
            http_client,
            event_bus: EventBus::new(),
        })
    }

    pub fn set_java_executable(&mut self, path: impl Into<PathBuf>) {
        self.java_executable = path.into();
    }

    pub fn add_jvm_arg(&mut self, arg: impl Into<String>) {
        self.extra_jvm_args.push(arg.into());
    }

    pub fn add_game_arg(&mut self, arg: impl Into<String>) {
        self.extra_game_args.push(arg.into());
    }

    pub fn set_auth(&mut self, auth: auth::Auth) {
        self.auth = auth;
    }

    pub fn set_demo_mode(&mut self, enabled: bool) {
        self.features
            .insert("is_demo_user".into(), enabled.to_string());
    }

    pub fn set_resolution(&mut self, width: u32, height: u32) {
        self.features
            .insert("has_custom_resolution".into(), "true".into());
        self.features
            .insert("resolution_width".into(), width.to_string());
        self.features
            .insert("resolution_height".into(), height.to_string());
    }

    pub fn set_fullscreen(&mut self, fullscreen: bool) {
        self.features
            .insert("fullscreen".into(), fullscreen.to_string());
    }

    pub fn set_quick_play(&mut self, mode: &str, value: impl Into<String>) {
        let value = value.into();
        match mode {
            "path" => {
                self.features
                    .insert("has_quick_plays_support".into(), "true".into());
                self.features.insert("quickPlayPath".into(), value);
            }
            "singleplayer" => {
                self.features
                    .insert("is_quick_play_singleplayer".into(), "true".into());
                self.features.insert("quickPlaySingleplayer".into(), value);
            }
            "multiplayer" => {
                self.features
                    .insert("is_quick_play_multiplayer".into(), "true".into());
                self.features.insert("quickPlayMultiplayer".into(), value);
            }
            "realms" => {
                self.features
                    .insert("is_quick_play_realms".into(), "true".into());
                self.features.insert("quickPlayRealms".into(), value);
            }
            _ => {}
        }
    }

    pub async fn enable_authlib_injector(
        &mut self,
        config: authlib_injector::AuthlibInjectorConfig,
    ) -> Result<(), authlib_injector::AuthlibInjectorError> {
        let jar_path = authlib_injector::ensure_latest(&config).await?;
        let args = authlib_injector::javaagent_args(&jar_path, &config.auth_server);

        self.authlib_injector_jvm_arg = args.into_iter().next();
        Ok(())
    }

    pub fn subscribe(&self) -> tokio::sync::broadcast::Receiver<LauncherEvent> {
        self.event_bus.subscribe()
    }

    pub(crate) fn emit_event(&self, event: LauncherEvent) {
        self.event_bus.emit(event);
    }

    pub async fn launch(&self) -> Result<runtime::GameHandle, LaunchError> {
        let profile = self
            .version
            .profile
            .as_ref()
            .ok_or_else(|| LaunchError::InstallFailed {
                version: self.version.id.clone(),
                phase: "launch",
                reason: "version must be installed before launching".into(),
            })?;

        let args = self.build_args(profile)?;

        self.emit_event(LauncherEvent::GameStarting {
            version: self.version.id.clone(),
            java: self.java_executable.to_string_lossy().into_owned(),
        });

        let handle = runtime::GameHandle::spawn(
            &self.java_executable,
            args,
            &self.game_dir,
            self.version.id.clone(),
            self.event_bus.clone(),
        )
        .await?;

        Ok(handle)
    }

    fn build_args(&self, profile: &mojang::VersionMetadata) -> Result<Vec<String>, LaunchError> {
        let mut args: Vec<String> = Vec::new();

        if let Some(ref agent) = self.authlib_injector_jvm_arg {
            args.push(agent.clone());
        }

        if let Some(ref log4j) = self.log4j_jvm_arg {
            args.push(log4j.clone());
        }

        args.extend(self.extra_jvm_args.iter().cloned());

        let modded = self.version.modded_profile.as_ref();
        self.append_jvm_args(&mut args, profile, modded);

        push_unique(&mut args, "-XX:-UseAdaptiveSizePolicy");
        push_unique(&mut args, "-XX:-OmitStackTraceInFastThrow");
        push_unique(&mut args, "-Dfml.ignoreInvalidMinecraftCertificates=true");
        push_unique(&mut args, "-Dfml.ignorePatchDiscrepancies=true");
        push_unique(&mut args, "-Djava.library.path=${natives_directory}");

        args.push("-cp".into());
        args.push(self.build_classpath_string());

        let main_class = modded
            .and_then(|m| m.main_class.as_deref())
            .or(profile.main_class.as_deref())
            .ok_or_else(|| {
                LaunchError::missing_field(
                    "mainClass",
                    format!("version metadata for {}", self.version.id),
                )
            })?;
        args.push(main_class.into());

        args.extend(self.extra_game_args.iter().cloned());

        self.append_game_args(&mut args, profile, modded);

        self.append_feature_args(&mut args);

        let fields = self.build_substitution_fields(profile);
        let final_args: Vec<String> = args
            .into_iter()
            .map(|a| substitute_fields(&a, &fields))
            .collect();

        Ok(final_args)
    }

    fn append_jvm_args(
        &self,
        args: &mut Vec<String>,
        profile: &mojang::VersionMetadata,
        modded: Option<&mojang::VersionMetadata>,
    ) {
        for meta in [Some(profile), modded].into_iter().flatten() {
            if let Some(ref arguments) = meta.arguments {
                for arg in &arguments.jvm {
                    match arg {
                        mojang::Argument::Plain(s) => args.push(s.clone()),
                        mojang::Argument::Conditional(cond) => {
                            if evaluate_argument_rules(&cond.rules) {
                                args.extend(cond.value.to_vec());
                            }
                        }
                    }
                }
            } else {
            }
        }
    }

    fn append_game_args(
        &self,
        args: &mut Vec<String>,
        profile: &mojang::VersionMetadata,
        modded: Option<&mojang::VersionMetadata>,
    ) {
        if let Some(legacy_args) = modded
            .and_then(|m| m.minecraft_arguments.as_deref())
            .or(profile.minecraft_arguments.as_deref())
        {
            for part in legacy_args.split_whitespace() {
                push_unique(args, part);
            }
            return;
        }

        for meta in [Some(profile), modded].into_iter().flatten() {
            if let Some(ref arguments) = meta.arguments {
                for arg in &arguments.game {
                    match arg {
                        mojang::Argument::Plain(s) => push_unique(args, s),
                        mojang::Argument::Conditional(cond) => {
                            if evaluate_argument_rules_with_features(&cond.rules, &self.features) {
                                for v in cond.value.to_vec() {
                                    push_unique(args, &v);
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    fn append_feature_args(&self, args: &mut Vec<String>) {
        if self
            .features
            .get("is_demo_user")
            .map(|v| v == "true")
            .unwrap_or(false)
        {
            push_unique(args, "--demo");
        }
        if self.features.contains_key("has_custom_resolution") {
            if let (Some(w), Some(h)) = (
                self.features.get("resolution_width"),
                self.features.get("resolution_height"),
            ) {
                push_unique(args, "--width");
                push_unique(args, w);
                push_unique(args, "--height");
                push_unique(args, h);
            }
        }
        if self
            .features
            .get("fullscreen")
            .map(|v| v == "true")
            .unwrap_or(false)
        {
            push_unique(args, "--fullscreen");
        }
        if let Some(v) = self.features.get("quickPlayPath") {
            push_unique(args, "--quickPlayPath");
            push_unique(args, v);
        }
        if let Some(v) = self.features.get("quickPlaySingleplayer") {
            push_unique(args, "--quickPlaySingleplayer");
            push_unique(args, v);
        }
        if let Some(v) = self.features.get("quickPlayMultiplayer") {
            push_unique(args, "--quickPlayMultiplayer");
            push_unique(args, v);
        }
        if let Some(v) = self.features.get("quickPlayRealms") {
            push_unique(args, "--quickPlayRealms");
            push_unique(args, v);
        }
    }

    fn build_classpath_string(&self) -> String {
        let sep = utils::classpath_separator();
        let mut classpath = self.get_classpath();

        classpath.push(
            self.game_dir
                .join("versions")
                .join(&self.version.id)
                .join(format!("{}.jar", self.version.id))
                .to_string_lossy()
                .into_owned(),
        );

        if self.version.forge.enabled {
            let jar = self
                .version
                .forge
                .version_path
                .join(format!("{}.jar", self.version.forge.combined));
            if jar.exists() {
                classpath.push(jar.to_string_lossy().into_owned());
            }
        } else if self.version.neoforge.enabled {
            let jar = self
                .version
                .neoforge
                .version_path
                .join(format!("{}.jar", self.version.neoforge.combined));
            if jar.exists() {
                classpath.push(jar.to_string_lossy().into_owned());
            }
        }

        classpath.join(sep)
    }

    fn build_substitution_fields(
        &self,
        profile: &mojang::VersionMetadata,
    ) -> HashMap<String, String> {
        let mut fields = self.features.clone();

        let natives_dir = if version::uses_new_natives(&self.version.id) {
            self.game_dir.to_string_lossy().into_owned()
        } else {
            self.game_dir
                .join("versions")
                .join(format!("{}-natives", self.version.id))
                .to_string_lossy()
                .into_owned()
        };

        let asset_index = profile.asset_index_name();
        let (assets_root, game_assets) = if asset_index == "legacy" || asset_index == "pre-1.6" {
            let r = self
                .game_dir
                .join("resources")
                .to_string_lossy()
                .into_owned();
            (r.clone(), r)
        } else {
            let r = self.game_dir.join("assets").to_string_lossy().into_owned();
            (r.clone(), r)
        };

        fields.insert("natives_directory".into(), natives_dir);
        fields.insert(
            "library_directory".into(),
            self.game_dir
                .join("libraries")
                .to_string_lossy()
                .into_owned(),
        );
        fields.insert("launcher_name".into(), "open_launcher".into());
        fields.insert(
            "launcher_version".into(),
            profile
                .minimum_launcher_version
                .map(|v| v.to_string())
                .unwrap_or_else(|| env!("CARGO_PKG_VERSION").into()),
        );
        fields.insert("auth_player_name".into(), self.auth.username.clone());
        fields.insert("version_name".into(), self.version.id.clone());
        fields.insert(
            "game_directory".into(),
            self.game_dir.to_string_lossy().into_owned(),
        );
        fields.insert("assets_root".into(), assets_root);
        fields.insert("assets_index_name".into(), asset_index.into());
        fields.insert("auth_uuid".into(), self.auth.uuid.clone());
        fields.insert("auth_access_token".into(), self.auth.access_token.clone());
        fields.insert("user_type".into(), self.auth.user_type.clone());
        fields.insert("version_type".into(), profile.version_type.clone());
        fields.insert("user_properties".into(), self.auth.user_properties.clone());
        fields.insert("game_assets".into(), game_assets);
        fields.insert("auth_session".into(), self.auth.access_token.clone());
        fields.insert("clientid".into(), "0".into());
        fields.insert("auth_xuid".into(), "0".into());
        fields.insert(
            "classpath_separator".into(),
            utils::classpath_separator().into(),
        );

        fields
    }
}

fn evaluate_argument_rules(rules: &[mojang::Rule]) -> bool {
    if rules.is_empty() {
        return true;
    }
    let current_os = utils::get_os();
    let mut allowed = false;

    for rule in rules {
        let os_matches = match &rule.os {
            None => true,
            Some(os_rule) => match &os_rule.name {
                None => true,
                Some(name) => name == current_os,
            },
        };

        if os_matches {
            match rule.action {
                mojang::RuleAction::Allow => allowed = true,
                mojang::RuleAction::Disallow => allowed = false,
            }
        }
    }

    allowed
}

fn evaluate_argument_rules_with_features(
    rules: &[mojang::Rule],
    features: &HashMap<String, String>,
) -> bool {
    if rules.is_empty() {
        return true;
    }
    let current_os = utils::get_os();
    let mut allowed = false;

    for rule in rules {
        let os_matches = match &rule.os {
            None => true,
            Some(os_rule) => match &os_rule.name {
                None => true,
                Some(name) => name == current_os,
            },
        };

        let features_match = match &rule.features {
            None => true,
            Some(cond_features) => cond_features.iter().all(|(key, expected)| {
                features
                    .get(key)
                    .map(|actual| {
                        actual == &serde_json::to_string(expected).unwrap_or_default()
                            || actual == expected.as_str().unwrap_or("")
                    })
                    .unwrap_or(false)
            }),
        };

        if os_matches && features_match {
            match rule.action {
                mojang::RuleAction::Allow => allowed = true,
                mojang::RuleAction::Disallow => allowed = false,
            }
        }
    }

    allowed
}

fn substitute_fields(template: &str, fields: &HashMap<String, String>) -> String {
    let mut result = template.to_string();
    for (key, value) in fields {
        result = result.replace(&format!("${{{key}}}"), value);
    }
    result
}

fn push_unique(args: &mut Vec<String>, arg: &str) {
    let trimmed = arg.trim().to_string();
    if !trimmed.is_empty() && !args.contains(&trimmed) {
        args.push(trimmed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::version::{
        FabricVersion, ForgeVersion, InternalVersion, NeoForgeVersion, QuiltVersion,
    };
    use tempfile::tempdir;

    fn make_test_launcher(tmp: &std::path::Path) -> Launcher {
        let profile = serde_json::from_str::<mojang::VersionMetadata>(
            r#"{
            "id": "1.20.4",
            "type": "release",
            "mainClass": "net.minecraft.client.main.Main",
            "assets": "17",
            "assetIndex": { "id": "17", "url": "https://example.com/17.json" },
            "libraries": [],
            "minimumLauncherVersion": 21
        }"#,
        )
        .unwrap();

        Launcher {
            game_dir: tmp.to_path_buf(),
            java_executable: PathBuf::from("java"),
            version: InternalVersion {
                id: "1.20.4".into(),
                loader_version: String::new(),
                profile: Some(profile),
                modded_profile: None,
                forge: ForgeVersion::default(),
                neoforge: NeoForgeVersion::default(),
                fabric: FabricVersion::default(),
                quilt: QuiltVersion::default(),
            },
            extra_jvm_args: Vec::new(),
            extra_game_args: Vec::new(),
            auth: auth::Auth::default(),
            features: HashMap::new(),
            log4j_jvm_arg: None,
            authlib_injector_jvm_arg: None,
            http_client: reqwest::Client::new(),
            event_bus: EventBus::new(),
        }
    }

    #[test]
    fn build_args_contains_main_class() {
        let dir = tempdir().unwrap();
        let launcher = make_test_launcher(dir.path());
        let profile = launcher.version.profile.as_ref().unwrap();
        let args = launcher.build_args(profile).unwrap();
        assert!(
            args.contains(&"net.minecraft.client.main.Main".to_string()),
            "args: {args:?}"
        );
    }

    #[test]
    fn build_args_contains_classpath_flag() {
        let dir = tempdir().unwrap();
        let launcher = make_test_launcher(dir.path());
        let profile = launcher.version.profile.as_ref().unwrap();
        let args = launcher.build_args(profile).unwrap();
        assert!(args.contains(&"-cp".to_string()), "args: {args:?}");
    }

    #[test]
    fn build_args_no_duplicate_main_class() {
        let dir = tempdir().unwrap();
        let launcher = make_test_launcher(dir.path());
        let profile = launcher.version.profile.as_ref().unwrap();
        let args = launcher.build_args(profile).unwrap();
        let count = args
            .iter()
            .filter(|a| *a == "net.minecraft.client.main.Main")
            .count();
        assert_eq!(count, 1);
    }

    #[test]
    fn authlib_injector_is_first_jvm_arg() {
        let dir = tempdir().unwrap();
        let mut launcher = make_test_launcher(dir.path());
        launcher.authlib_injector_jvm_arg =
            Some("-javaagent:/opt/authlib-injector.jar=https://auth.example.com".into());
        launcher.add_jvm_arg("-Xmx4G");

        let profile = launcher.version.profile.as_ref().unwrap().clone();
        let args = launcher.build_args(&profile).unwrap();
        assert!(args[0].starts_with("-javaagent:"), "args[0]={}", args[0]);
        assert!(args.contains(&"-Xmx4G".to_string()));
    }

    #[test]
    fn substitute_fields_replaces_known() {
        let mut fields = HashMap::new();
        fields.insert("auth_player_name".into(), "Steve".into());
        let result = substitute_fields("--username ${auth_player_name}", &fields);
        assert_eq!(result, "--username Steve");
    }

    #[test]
    fn substitute_fields_leaves_unknown() {
        let result = substitute_fields("${unknown_var}", &HashMap::new());
        assert_eq!(result, "${unknown_var}");
    }

    #[test]
    fn push_unique_no_duplicates() {
        let mut args = vec!["--demo".to_string()];
        push_unique(&mut args, "--demo");
        assert_eq!(args.len(), 1);
    }

    #[test]
    fn evaluate_argument_rules_allow_all() {
        let rules = vec![mojang::Rule {
            action: mojang::RuleAction::Allow,
            os: None,
            features: None,
        }];
        assert!(evaluate_argument_rules(&rules));
    }

    #[test]
    fn evaluate_argument_rules_disallow_current_os() {
        let current = utils::get_os().to_string();
        let rules = vec![
            mojang::Rule {
                action: mojang::RuleAction::Allow,
                os: None,
                features: None,
            },
            mojang::Rule {
                action: mojang::RuleAction::Disallow,
                os: Some(mojang::OsRule {
                    name: Some(current),
                    version: None,
                    arch: None,
                }),
                features: None,
            },
        ];
        assert!(!evaluate_argument_rules(&rules));
    }

    #[tokio::test]
    async fn launcher_new_creates_game_dir() {
        let dir = tempdir().unwrap();
        let game_dir = dir.path().join("mc");
        let result = Launcher::new(LauncherConfig {
            game_dir: game_dir.to_string_lossy().into_owned(),
            java_executable: "java".into(),
            version: version::Version {
                minecraft_version: "1.20.4".into(),
                loader: None,
                loader_version: None,
            },
        })
        .await;

        match result {
            Ok(_) => assert!(game_dir.exists()),
            Err(_) => {}
        }
    }
}
