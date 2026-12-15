use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct VersionManifest {
    pub latest: VersionManifestLatest,
    pub versions: Vec<VersionManifestEntry>,
}

impl VersionManifest {
    pub fn find_version(&self, id: &str) -> Option<&VersionManifestEntry> {
        self.versions.iter().find(|v| v.id == id)
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct VersionManifestLatest {
    pub release: String,
    pub snapshot: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct VersionManifestEntry {
    pub id: String,

    #[serde(rename = "type")]
    pub version_type: String,
    pub url: String,
    pub time: String,
    #[serde(rename = "releaseTime")]
    pub release_time: String,

    pub sha1: Option<String>,

    #[serde(rename = "complianceLevel")]
    pub compliance_level: Option<u32>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VersionMetadata {
    pub id: String,

    #[serde(rename = "type")]
    pub version_type: String,

    pub arguments: Option<VersionArguments>,
    #[serde(rename = "minecraftArguments")]
    pub minecraft_arguments: Option<String>,
    pub asset_index: Option<AssetIndex>,

    pub assets: Option<String>,
    pub downloads: Option<VersionDownloads>,
    pub libraries: Vec<Library>,
    pub main_class: Option<String>,
    pub minimum_launcher_version: Option<u32>,
    pub java_version: Option<JavaVersion>,
    pub logging: Option<Logging>,
}

impl VersionMetadata {
    pub fn asset_index_name(&self) -> &str {
        self.assets.as_deref().unwrap_or("legacy")
    }

    pub fn main_class_or_err(&self) -> Result<&str, crate::error::LaunchError> {
        self.main_class
            .as_deref()
            .ok_or_else(|| crate::error::LaunchError::missing_field("mainClass", &self.id))
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct VersionArguments {
    #[serde(default)]
    pub jvm: Vec<Argument>,
    #[serde(default)]
    pub game: Vec<Argument>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(untagged)]
pub enum Argument {
    Plain(String),
    Conditional(ConditionalArgument),
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ConditionalArgument {
    pub rules: Vec<Rule>,

    pub value: ArgumentValue,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(untagged)]
pub enum ArgumentValue {
    Single(String),
    List(Vec<String>),
}

impl ArgumentValue {
    pub fn strings(&self) -> Vec<&str> {
        match self {
            ArgumentValue::Single(s) => vec![s.as_str()],
            ArgumentValue::List(v) => v.iter().map(String::as_str).collect(),
        }
    }

    pub fn to_vec(&self) -> Vec<String> {
        match self {
            ArgumentValue::Single(s) => vec![s.clone()],
            ArgumentValue::List(v) => v.clone(),
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Rule {
    pub action: RuleAction,
    pub os: Option<OsRule>,
    pub features: Option<HashMap<String, serde_json::Value>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum RuleAction {
    Allow,
    Disallow,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct OsRule {
    pub name: Option<String>,

    pub version: Option<String>,

    pub arch: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct VersionDownloads {
    pub client: Option<DownloadArtifact>,
    pub server: Option<DownloadArtifact>,
    pub client_mappings: Option<DownloadArtifact>,
    pub server_mappings: Option<DownloadArtifact>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct DownloadArtifact {
    pub url: String,
    pub sha1: Option<String>,
    pub size: Option<u64>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Library {
    pub name: String,

    pub url: Option<String>,
    pub downloads: Option<LibraryDownloads>,
    #[serde(default)]
    pub rules: Vec<Rule>,
    pub natives: Option<HashMap<String, String>>,
    pub extract: Option<LibraryExtract>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct LibraryDownloads {
    pub artifact: Option<LibraryArtifact>,
    pub classifiers: Option<HashMap<String, LibraryArtifact>>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct LibraryArtifact {
    pub path: Option<String>,
    pub url: String,
    pub sha1: Option<String>,
    pub size: Option<u64>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct LibraryExtract {
    #[serde(default)]
    pub exclude: Vec<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetIndex {
    pub id: String,
    pub url: String,
    pub sha1: Option<String>,
    pub size: Option<u64>,

    pub total_size: Option<u64>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct AssetIndexFile {
    pub objects: HashMap<String, AssetObject>,

    #[serde(default)]
    pub map_to_resources: bool,

    #[serde(default)]
    pub virtual_: bool,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct AssetObject {
    pub hash: String,
    pub size: u64,
}

impl AssetObject {
    pub fn hash_prefix(&self) -> &str {
        &self.hash[..2]
    }

    pub fn cdn_url(&self) -> String {
        format!(
            "https://resources.download.minecraft.net/{}/{}",
            self.hash_prefix(),
            self.hash
        )
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JavaVersion {
    pub component: String,
    pub major_version: u32,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Logging {
    pub client: Option<LoggingClient>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct LoggingClient {
    pub argument: Option<String>,
    pub file: Option<LoggingFile>,
    #[serde(rename = "type")]
    pub log_type: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct LoggingFile {
    pub id: Option<String>,
    pub sha1: Option<String>,
    pub size: Option<u64>,
    pub url: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ForgeInstallProfile {
    pub minecraft: Option<String>,

    #[serde(default)]
    pub data: HashMap<String, ForgeDataEntry>,

    #[serde(default)]
    pub processors: Vec<ForgeProcessor>,

    #[serde(default)]
    pub libraries: Vec<Library>,

    #[serde(rename = "versionInfo")]
    pub version_info: Option<serde_json::Value>,

    pub install: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ForgeDataEntry {
    pub client: Option<String>,
    pub server: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ForgeProcessor {
    pub jar: String,
    #[serde(default)]
    pub classpath: Vec<String>,
    #[serde(default)]
    pub args: Vec<String>,

    pub sides: Option<Vec<String>>,

    pub outputs: Option<HashMap<String, String>>,
}

impl ForgeProcessor {
    pub fn is_client_side(&self) -> bool {
        match &self.sides {
            None => true,
            Some(sides) => sides.iter().any(|s| s == "client"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_version_manifest() {
        let json = r#"{
            "latest": { "release": "1.20.4", "snapshot": "24w14a" },
            "versions": [
                {
                    "id": "1.20.4",
                    "type": "release",
                    "url": "https://example.com/1.20.4.json",
                    "time": "2024-01-01T00:00:00+00:00",
                    "releaseTime": "2023-12-07T12:56:20+00:00",
                    "sha1": "aabbcc",
                    "complianceLevel": 1
                },
                {
                    "id": "24w14a",
                    "type": "snapshot",
                    "url": "https://example.com/24w14a.json",
                    "time": "2024-04-03T12:00:00+00:00",
                    "releaseTime": "2024-04-03T12:00:00+00:00"
                }
            ]
        }"#;
        let m: VersionManifest = serde_json::from_str(json).unwrap();
        assert_eq!(m.latest.release, "1.20.4");
        assert_eq!(m.latest.snapshot, "24w14a");
        assert_eq!(m.versions.len(), 2);
        assert!(m.find_version("1.20.4").is_some());
        assert!(m.find_version("99.0.0").is_none());

        assert!(m.find_version("24w14a").unwrap().sha1.is_none());
    }

    #[test]
    fn parse_version_metadata_modern() {
        let json = r#"{
            "id": "1.20.4",
            "type": "release",
            "mainClass": "net.minecraft.client.main.Main",
            "assets": "17",
            "assetIndex": {
                "id": "17",
                "url": "https://example.com/17.json",
                "sha1": "abc",
                "size": 1234,
                "totalSize": 999999
            },
            "downloads": {
                "client": {
                    "url": "https://example.com/client.jar",
                    "sha1": "deadbeef",
                    "size": 50000000
                }
            },
            "arguments": {
                "jvm": ["--Xmx2G", {
                    "rules": [{"action": "allow", "os": {"name": "windows"}}],
                    "value": ["-XX:HeapDumpPath=MojangTricksIntelDriversForPerformance_javaw.exe_minecraft.exe.heapdump"]
                }],
                "game": ["--username", "${auth_player_name}"]
            },
            "libraries": [],
            "minimumLauncherVersion": 21
        }"#;
        let m: VersionMetadata = serde_json::from_str(json).unwrap();
        assert_eq!(m.id, "1.20.4");
        assert_eq!(
            m.main_class_or_err().unwrap(),
            "net.minecraft.client.main.Main"
        );
        assert_eq!(m.asset_index_name(), "17");
        let args = m.arguments.as_ref().unwrap();
        assert_eq!(args.jvm.len(), 2);
        assert_eq!(args.game.len(), 2);
        let client = m.downloads.as_ref().unwrap().client.as_ref().unwrap();
        assert_eq!(client.sha1.as_deref(), Some("deadbeef"));
    }

    #[test]
    fn parse_version_metadata_legacy_arguments() {
        let json = r#"{
            "id": "1.7.10",
            "type": "release",
            "mainClass": "net.minecraft.client.main.Main",
            "minecraftArguments": "--username ${auth_player_name} --version ${version_name}",
            "libraries": [],
            "assets": "1.7.10"
        }"#;
        let m: VersionMetadata = serde_json::from_str(json).unwrap();
        assert!(m.arguments.is_none());
        assert!(m.minecraft_arguments.is_some());
        assert_eq!(m.asset_index_name(), "1.7.10");
    }

    #[test]
    fn parse_version_metadata_missing_main_class() {
        let json = r#"{
            "id": "1.0.0",
            "type": "old_alpha",
            "libraries": []
        }"#;
        let m: VersionMetadata = serde_json::from_str(json).unwrap();
        assert!(m.main_class_or_err().is_err());
    }

    #[test]
    fn parse_library_with_rules_and_natives() {
        let json = r#"{
            "name": "org.lwjgl:lwjgl-glfw:3.3.1",
            "downloads": {
                "artifact": {
                    "path": "org/lwjgl/lwjgl-glfw/3.3.1/lwjgl-glfw-3.3.1.jar",
                    "url": "https://libraries.minecraft.net/org/lwjgl/lwjgl-glfw/3.3.1/lwjgl-glfw-3.3.1.jar",
                    "sha1": "aabb",
                    "size": 100000
                },
                "classifiers": {
                    "natives-windows": {
                        "path": "org/lwjgl/lwjgl-glfw/3.3.1/lwjgl-glfw-3.3.1-natives-windows.jar",
                        "url": "https://libraries.minecraft.net/org/lwjgl/lwjgl-glfw/3.3.1/lwjgl-glfw-3.3.1-natives-windows.jar",
                        "sha1": "ccdd",
                        "size": 50000
                    }
                }
            },
            "rules": [{"action": "allow"}]
        }"#;
        let lib: Library = serde_json::from_str(json).unwrap();
        assert_eq!(lib.name, "org.lwjgl:lwjgl-glfw:3.3.1");
        assert_eq!(lib.rules.len(), 1);
        let classifiers = lib.downloads.unwrap().classifiers.unwrap();
        assert!(classifiers.contains_key("natives-windows"));
    }

    #[test]
    fn parse_asset_index_file() {
        let json = r#"{
            "objects": {
                "minecraft/sounds/ambient/cave/cave1.ogg": {
                    "hash": "1df0c37c5c7c89d6b5c08bf0e8e929f0c38b16a7",
                    "size": 69838
                }
            }
        }"#;
        let idx: AssetIndexFile = serde_json::from_str(json).unwrap();
        let obj = idx
            .objects
            .get("minecraft/sounds/ambient/cave/cave1.ogg")
            .unwrap();
        assert_eq!(obj.hash_prefix(), "1d");
        assert!(obj.cdn_url().contains("1df0c37c"));
    }

    #[test]
    fn parse_asset_index_legacy_flag() {
        let json = r#"{ "objects": {}, "map_to_resources": true }"#;
        let idx: AssetIndexFile = serde_json::from_str(json).unwrap();
        assert!(idx.map_to_resources);
    }

    #[test]
    fn argument_value_to_vec_single() {
        let v = ArgumentValue::Single("hello".into());
        assert_eq!(v.to_vec(), vec!["hello"]);
    }

    #[test]
    fn argument_value_to_vec_list() {
        let v = ArgumentValue::List(vec!["a".into(), "b".into()]);
        assert_eq!(v.to_vec(), vec!["a", "b"]);
    }

    #[test]
    fn forge_processor_client_side() {
        let p = ForgeProcessor {
            jar: "foo:bar:1.0".into(),
            classpath: vec![],
            args: vec![],
            sides: Some(vec!["client".into(), "server".into()]),
            outputs: None,
        };
        assert!(p.is_client_side());

        let server_only = ForgeProcessor {
            sides: Some(vec!["server".into()]),
            ..p.clone()
        };
        assert!(!server_only.is_client_side());

        let no_sides = ForgeProcessor { sides: None, ..p };
        assert!(no_sides.is_client_side());
    }

    #[test]
    fn parse_forge_install_profile() {
        let json = r#"{
            "minecraft": "1.20.4",
            "data": {
                "BINPATCH": { "client": "/data/client.lzma", "server": "/data/server.lzma" }
            },
            "processors": [
                {
                    "jar": "net.minecraftforge:binarypatcher:1.0.12",
                    "classpath": ["some:lib:1.0"],
                    "args": ["--clean", "{MINECRAFT_JAR}", "--output", "{MC_UNPACKED}"],
                    "sides": ["client"]
                }
            ],
            "libraries": []
        }"#;
        let profile: ForgeInstallProfile = serde_json::from_str(json).unwrap();
        assert_eq!(profile.minecraft.as_deref(), Some("1.20.4"));
        assert!(profile.data.contains_key("BINPATCH"));
        assert_eq!(profile.processors.len(), 1);
        assert!(profile.processors[0].is_client_side());
    }
}
