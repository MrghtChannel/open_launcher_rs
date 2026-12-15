use std::{
    fmt,
    path::{Path, PathBuf},
};

use serde::Deserialize;
use sha2::{Digest as Sha2Digest, Sha256};
use tokio::{fs, io::AsyncWriteExt};

#[derive(Debug)]
pub enum AuthlibInjectorError {
    Http(reqwest::Error),
    Io(std::io::Error),
    InvalidResponse(String),
    ChecksumMismatch { expected: String, actual: String },
}

impl fmt::Display for AuthlibInjectorError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Http(e) => write!(f, "authlib-injector HTTP error: {e}"),
            Self::Io(e) => write!(f, "authlib-injector I/O error: {e}"),
            Self::InvalidResponse(msg) => write!(f, "authlib-injector invalid API response: {msg}"),
            Self::ChecksumMismatch { expected, actual } => write!(
                f,
                "authlib-injector checksum mismatch: expected {expected}, got {actual}"
            ),
        }
    }
}

impl std::error::Error for AuthlibInjectorError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Http(e) => Some(e),
            Self::Io(e) => Some(e),
            _ => None,
        }
    }
}

impl From<reqwest::Error> for AuthlibInjectorError {
    fn from(e: reqwest::Error) -> Self {
        Self::Http(e)
    }
}

impl From<std::io::Error> for AuthlibInjectorError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e)
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct AuthlibChecksums {
    pub sha256: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct AuthlibArtifact {
    pub build_number: u64,
    pub version: String,
    pub release_time: Option<String>,
    pub download_url: String,
    pub checksums: AuthlibChecksums,
}

#[derive(Debug, Clone, Deserialize)]
pub struct AuthlibArtifactSummary {
    pub build_number: u64,
    pub version: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct AuthlibArtifactList {
    pub latest_build_number: u64,
    pub artifacts: Vec<AuthlibArtifactSummary>,
}

#[derive(Debug, Clone)]
pub enum AuthlibInjectorSource {
    Official,
    Bmclapi,
    Custom(String),
}

impl AuthlibInjectorSource {
    pub fn base_url(&self) -> &str {
        match self {
            Self::Official => "https://authlib-injector.yushi.moe/",
            Self::Bmclapi => "https://bmclapi2.bangbang93.com/mirrors/authlib-injector/",
            Self::Custom(url) => url.as_str(),
        }
    }
}

impl Default for AuthlibInjectorSource {
    fn default() -> Self {
        Self::Official
    }
}

#[derive(Debug, Clone)]
pub struct AuthlibInjectorConfig {
    pub cache_dir: PathBuf,
    pub auth_server: String,
    pub source: AuthlibInjectorSource,
}

impl AuthlibInjectorConfig {
    pub fn new(cache_dir: impl Into<PathBuf>, auth_server: impl Into<String>) -> Self {
        Self {
            cache_dir: cache_dir.into(),
            auth_server: auth_server.into(),
            source: AuthlibInjectorSource::default(),
        }
    }

    pub fn with_source(mut self, source: AuthlibInjectorSource) -> Self {
        self.source = source;
        self
    }
}

pub async fn fetch_artifacts(
    source: &AuthlibInjectorSource,
) -> Result<AuthlibArtifactList, AuthlibInjectorError> {
    let url = format!("{}artifacts.json", source.base_url());
    let response = reqwest::get(&url).await?;

    if !response.status().is_success() {
        return Err(AuthlibInjectorError::InvalidResponse(format!(
            "GET {} returned HTTP {}",
            url,
            response.status()
        )));
    }

    response
        .json::<AuthlibArtifactList>()
        .await
        .map_err(|e| AuthlibInjectorError::InvalidResponse(e.to_string()))
}

pub async fn fetch_latest(
    source: &AuthlibInjectorSource,
) -> Result<AuthlibArtifact, AuthlibInjectorError> {
    let url = format!("{}artifact/latest.json", source.base_url());
    let response = reqwest::get(&url).await?;

    if !response.status().is_success() {
        return Err(AuthlibInjectorError::InvalidResponse(format!(
            "GET {} returned HTTP {}",
            url,
            response.status()
        )));
    }

    response
        .json::<AuthlibArtifact>()
        .await
        .map_err(|e| AuthlibInjectorError::InvalidResponse(e.to_string()))
}

pub async fn fetch_artifact(
    source: &AuthlibInjectorSource,
    build_number: u64,
) -> Result<AuthlibArtifact, AuthlibInjectorError> {
    let url = format!("{}artifact/{}.json", source.base_url(), build_number);
    let response = reqwest::get(&url).await?;

    if !response.status().is_success() {
        return Err(AuthlibInjectorError::InvalidResponse(format!(
            "GET {} returned HTTP {}",
            url,
            response.status()
        )));
    }

    response
        .json::<AuthlibArtifact>()
        .await
        .map_err(|e| AuthlibInjectorError::InvalidResponse(e.to_string()))
}

fn sha256_hex(data: &[u8]) -> String {
    let digest = Sha256::digest(data);
    format!("{:x}", digest)
}

fn verify_sha256(data: &[u8], expected_hex: &str) -> Result<(), AuthlibInjectorError> {
    let actual = sha256_hex(data);
    if actual != expected_hex.to_lowercase() {
        return Err(AuthlibInjectorError::ChecksumMismatch {
            expected: expected_hex.to_lowercase(),
            actual,
        });
    }
    Ok(())
}

fn cached_jar_path(cache_dir: &Path, version: &str) -> PathBuf {
    cache_dir.join(format!("authlib-injector-{}.jar", version))
}

fn temp_jar_path(cache_dir: &Path) -> PathBuf {
    cache_dir.join("authlib-injector.jar.download")
}

async fn check_cache(cache_dir: &Path, artifact: &AuthlibArtifact) -> Option<PathBuf> {
    let jar_path = cached_jar_path(cache_dir, &artifact.version);
    let data = fs::read(&jar_path).await.ok()?;
    verify_sha256(&data, &artifact.checksums.sha256).ok()?;
    Some(jar_path)
}

async fn download_jar(
    cache_dir: &Path,
    artifact: &AuthlibArtifact,
) -> Result<PathBuf, AuthlibInjectorError> {
    let jar_path = cached_jar_path(cache_dir, &artifact.version);
    let tmp_path = temp_jar_path(cache_dir);

    fs::create_dir_all(cache_dir).await?;

    let response = reqwest::get(&artifact.download_url).await?;
    if !response.status().is_success() {
        return Err(AuthlibInjectorError::InvalidResponse(format!(
            "download GET {} returned HTTP {}",
            artifact.download_url,
            response.status()
        )));
    }
    let data = response.bytes().await?;

    verify_sha256(&data, &artifact.checksums.sha256)?;

    let mut file = fs::File::create(&tmp_path).await?;
    file.write_all(&data).await?;
    file.sync_all().await?;
    drop(file);

    fs::rename(&tmp_path, &jar_path).await?;

    Ok(jar_path)
}

pub async fn ensure_latest(
    config: &AuthlibInjectorConfig,
) -> Result<PathBuf, AuthlibInjectorError> {
    let artifact = fetch_latest(&config.source).await?;

    if let Some(cached) = check_cache(&config.cache_dir, &artifact).await {
        return Ok(cached);
    }

    download_jar(&config.cache_dir, &artifact).await
}

pub fn javaagent_args(jar_path: &Path, auth_server: &str) -> Vec<String> {
    let jar_str = jar_path.to_string_lossy();
    vec![format!("-javaagent:{}={}", jar_str, auth_server)]
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use tokio::fs;

    #[test]
    fn test_parse_artifact_latest() {
        let json = r#"{
            "build_number": 56,
            "version": "1.2.8",
            "release_time": "2026-07-11T17:14:13Z",
            "download_url": "https://authlib-injector.yushi.moe/artifact/56/authlib-injector-1.2.8.jar",
            "checksums": {
                "sha256": "9c7f4343e6c82034958ffb48c14a2cb0c85928be7283103ce17da00c6d5a7b10"
            }
        }"#;
        let artifact: AuthlibArtifact = serde_json::from_str(json).unwrap();
        assert_eq!(artifact.build_number, 56);
        assert_eq!(artifact.version, "1.2.8");
        assert_eq!(
            artifact.release_time.as_deref(),
            Some("2026-07-11T17:14:13Z")
        );
        assert!(artifact.download_url.contains("authlib-injector-1.2.8.jar"));
        assert_eq!(
            artifact.checksums.sha256,
            "9c7f4343e6c82034958ffb48c14a2cb0c85928be7283103ce17da00c6d5a7b10"
        );
    }

    #[test]
    fn test_parse_artifact_no_release_time() {
        let json = r#"{
            "build_number": 10,
            "version": "1.0.10-8aa3f20",
            "download_url": "https://authlib-injector.yushi.moe/artifact/10/authlib-injector-1.0.10.jar",
            "checksums": { "sha256": "aaaa" }
        }"#;
        let artifact: AuthlibArtifact = serde_json::from_str(json).unwrap();
        assert_eq!(artifact.build_number, 10);
        assert!(artifact.release_time.is_none());
    }

    #[test]
    fn test_parse_artifacts_list() {
        let json = r#"{
            "latest_build_number": 56,
            "artifacts": [
                { "build_number": 56, "version": "1.2.8" },
                { "build_number": 55, "version": "1.2.7" }
            ]
        }"#;
        let list: AuthlibArtifactList = serde_json::from_str(json).unwrap();
        assert_eq!(list.latest_build_number, 56);
        assert_eq!(list.artifacts.len(), 2);
        assert_eq!(list.artifacts[0].build_number, 56);
        assert_eq!(list.artifacts[1].version, "1.2.7");
    }

    #[test]
    fn test_sha256_correct() {
        let expected = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
        assert!(verify_sha256(&[], expected).is_ok());
    }

    #[test]
    fn test_sha256_mismatch() {
        let result = verify_sha256(b"hello", "000000");
        match result {
            Err(AuthlibInjectorError::ChecksumMismatch { expected, actual }) => {
                assert_eq!(expected, "000000");
                assert_ne!(actual, "000000");
            }
            other => panic!("expected ChecksumMismatch, got {:?}", other),
        }
    }

    #[test]
    fn test_sha256_case_insensitive() {
        let expected_upper = "E3B0C44298FC1C149AFBF4C8996FB92427AE41E4649B934CA495991B7852B855";
        assert!(verify_sha256(&[], expected_upper).is_ok());
    }

    #[test]
    fn test_javaagent_args_unix_path() {
        let path =
            PathBuf::from("/home/user/.launcher/authlib-injector/authlib-injector-1.2.8.jar");
        let args = javaagent_args(&path, "https://authserver.example.com");
        assert_eq!(args.len(), 1);
        assert_eq!(
            args[0],
            "-javaagent:/home/user/.launcher/authlib-injector/authlib-injector-1.2.8.jar=https://authserver.example.com"
        );
    }

    #[test]
    fn test_javaagent_args_windows_path_with_spaces() {
        let path = PathBuf::from(r"C:\Program Files\My Launcher\authlib-injector-1.2.8.jar");
        let args = javaagent_args(&path, "https://authserver.example.com");
        assert_eq!(args.len(), 1);
        assert!(args[0].starts_with("-javaagent:"));
        assert!(args[0].contains("Program Files"));
        assert!(args[0].ends_with("=https://authserver.example.com"));
    }

    #[test]
    fn test_javaagent_args_custom_auth_server() {
        let path = PathBuf::from("/opt/launcher/authlib-injector.jar");
        let args = javaagent_args(&path, "https://my.custom.auth/api");
        assert!(args[0].ends_with("=https://my.custom.auth/api"));
    }

    #[test]
    fn test_javaagent_args_single_element() {
        let path = PathBuf::from("/opt/launcher/authlib-injector.jar");
        let args = javaagent_args(&path, "https://auth.example.com");
        assert_eq!(args.len(), 1, "-javaagent must be a single argument");
    }

    #[test]
    fn test_official_source_url() {
        let source = AuthlibInjectorSource::Official;
        assert_eq!(source.base_url(), "https://authlib-injector.yushi.moe/");
    }

    #[test]
    fn test_bmclapi_source_url() {
        let source = AuthlibInjectorSource::Bmclapi;
        assert!(
            source
                .base_url()
                .contains("bmclapi2.bangbang93.com/mirrors/authlib-injector/")
        );
    }

    #[test]
    fn test_custom_source_url() {
        let source = AuthlibInjectorSource::Custom("https://my.mirror.example.com/".to_string());
        assert_eq!(source.base_url(), "https://my.mirror.example.com/");
    }

    #[test]
    fn test_default_source_is_official() {
        matches!(
            AuthlibInjectorSource::default(),
            AuthlibInjectorSource::Official
        );
    }

    #[test]
    fn test_config_new() {
        let cfg = AuthlibInjectorConfig::new(
            PathBuf::from("/tmp/cache"),
            "https://authserver.example.com",
        );
        assert_eq!(cfg.cache_dir, PathBuf::from("/tmp/cache"));
        assert_eq!(cfg.auth_server, "https://authserver.example.com");
        matches!(cfg.source, AuthlibInjectorSource::Official);
    }

    #[test]
    fn test_config_with_source_bmclapi() {
        let cfg = AuthlibInjectorConfig::new(PathBuf::from("/tmp/cache"), "https://example.com")
            .with_source(AuthlibInjectorSource::Bmclapi);
        matches!(cfg.source, AuthlibInjectorSource::Bmclapi);
    }

    #[test]
    fn test_cached_jar_path() {
        let dir = PathBuf::from("/tmp/cache");
        let path = cached_jar_path(&dir, "1.2.8");
        assert_eq!(path, PathBuf::from("/tmp/cache/authlib-injector-1.2.8.jar"));
    }

    #[test]
    fn test_temp_jar_path() {
        let dir = PathBuf::from("/tmp/cache");
        let path = temp_jar_path(&dir);
        assert_eq!(
            path,
            PathBuf::from("/tmp/cache/authlib-injector.jar.download")
        );
    }

    #[tokio::test]
    async fn test_cache_hit() {
        let dir = tempfile::tempdir().unwrap();
        let cache_dir = dir.path().to_path_buf();

        let data = b"fake jar bytes";
        let sha = sha256_hex(data);
        let artifact = AuthlibArtifact {
            build_number: 56,
            version: "1.2.8".to_string(),
            release_time: None,
            download_url: "https://example.com/fake.jar".to_string(),
            checksums: AuthlibChecksums { sha256: sha },
        };

        let jar_path = cached_jar_path(&cache_dir, &artifact.version);
        fs::write(&jar_path, data).await.unwrap();

        let result = check_cache(&cache_dir, &artifact).await;
        assert!(result.is_some());
        assert_eq!(result.unwrap(), jar_path);
    }

    #[tokio::test]
    async fn test_cache_miss_no_file() {
        let dir = tempfile::tempdir().unwrap();
        let artifact = AuthlibArtifact {
            build_number: 56,
            version: "1.2.8".to_string(),
            release_time: None,
            download_url: "https://example.com/fake.jar".to_string(),
            checksums: AuthlibChecksums {
                sha256: "aabbcc".to_string(),
            },
        };
        let result = check_cache(dir.path(), &artifact).await;
        assert!(result.is_none());
    }

    #[tokio::test]
    async fn test_cache_miss_corrupted_jar() {
        let dir = tempfile::tempdir().unwrap();
        let cache_dir = dir.path().to_path_buf();

        let artifact = AuthlibArtifact {
            build_number: 56,
            version: "1.2.8".to_string(),
            release_time: None,
            download_url: "https://example.com/fake.jar".to_string(),
            checksums: AuthlibChecksums {
                sha256: "correct_hash_here".to_string(),
            },
        };

        let jar_path = cached_jar_path(&cache_dir, &artifact.version);
        fs::write(&jar_path, b"corrupted data").await.unwrap();

        let result = check_cache(&cache_dir, &artifact).await;
        assert!(
            result.is_none(),
            "corrupted cached JAR must not be a cache hit"
        );
    }
}
