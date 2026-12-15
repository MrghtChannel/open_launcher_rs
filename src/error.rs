use std::path::PathBuf;
use thiserror::Error;

#[derive(Debug, Error)]
#[non_exhaustive]
pub enum LaunchError {
    #[error("HTTP request to {url} failed: {source}")]
    Http {
        url: String,
        #[source]
        source: reqwest::Error,
    },

    #[error("HTTP {status} from {url}")]
    HttpStatus { url: String, status: u16 },

    #[error("size mismatch for {url}: expected {expected} bytes, got {actual}")]
    SizeMismatch {
        url: String,
        expected: u64,
        actual: u64,
    },

    #[error("download of {url} failed after {attempts} attempt(s): {reason}")]
    DownloadExhausted {
        url: String,
        attempts: u32,
        reason: String,
    },

    #[error("download of {url} was cancelled")]
    DownloadCancelled { url: String },

    #[error("{operation} on {path}: {source}")]
    Fs {
        operation: &'static str,
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("failed to parse JSON from {source_description}: {source}")]
    Json {
        source_description: String,
        #[source]
        source: serde_json::Error,
    },

    #[error("missing or invalid field '{field}' in {source_description}")]
    MissingField {
        field: &'static str,
        source_description: String,
    },

    #[error("SHA-1 mismatch for {path}: expected {expected}, got {actual}")]
    Sha1Mismatch {
        path: PathBuf,
        expected: String,
        actual: String,
    },

    #[error("SHA-256 mismatch for {path}: expected {expected}, got {actual}")]
    Sha256Mismatch {
        path: PathBuf,
        expected: String,
        actual: String,
    },

    #[error("ZIP error processing {path}: {source}")]
    Zip {
        path: PathBuf,
        #[source]
        source: Box<dyn std::error::Error + Send + Sync + 'static>,
    },

    #[error("path traversal attempt in ZIP entry '{entry}' targeting {zip}")]
    PathTraversal { zip: PathBuf, entry: String },

    #[error("unsafe path in ZIP entry '{entry}' in {zip}: {reason}")]
    UnsafePath {
        zip: PathBuf,
        entry: String,
        reason: &'static str,
    },

    #[error("ZIP extraction limit exceeded for {zip}: {reason}")]
    ExtractionLimitExceeded { zip: PathBuf, reason: String },

    #[error("Minecraft version '{version}' not found in version manifest")]
    VersionNotFound { version: String },

    #[error("cannot parse Minecraft version string '{version}': {reason}")]
    InvalidVersionString {
        version: String,
        reason: &'static str,
    },

    #[error("install of version '{version}' is already in progress")]
    InstallInProgress { version: String },

    #[error("installation of '{version}' failed during {phase}: {reason}")]
    InstallFailed {
        version: String,
        phase: &'static str,
        reason: String,
    },

    #[error("Forge processor '{processor}' failed with exit code {exit_code}")]
    ProcessorFailed { processor: String, exit_code: i32 },

    #[error("Forge processor '{processor}' output integrity check failed")]
    ProcessorOutputInvalid { processor: String },

    #[error("failed to spawn game process '{executable}': {source}")]
    ProcessSpawn {
        executable: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("invalid game state transition from {from} to {to}")]
    InvalidStateTransition { from: String, to: String },

    #[error("game is already running (PID {pid})")]
    AlreadyRunning { pid: u32 },

    #[error("failed to stop process {pid}: {source}")]
    ProcessStop {
        pid: u32,
        #[source]
        source: std::io::Error,
    },

    #[error("operation '{operation}' was cancelled")]
    Cancelled { operation: &'static str },

    #[error("install swap failed for '{version}'; rollback {rollback_status}")]
    SwapFailed {
        version: String,
        rollback_status: &'static str,
    },

    #[error("{0}")]
    Other(String),
}

impl LaunchError {
    pub(crate) fn fs(op: &'static str, path: impl Into<PathBuf>, source: std::io::Error) -> Self {
        LaunchError::Fs {
            operation: op,
            path: path.into(),
            source,
        }
    }

    pub(crate) fn json(context: impl Into<String>, source: serde_json::Error) -> Self {
        LaunchError::Json {
            source_description: context.into(),
            source,
        }
    }

    pub(crate) fn http(url: impl Into<String>, source: reqwest::Error) -> Self {
        LaunchError::Http {
            url: url.into(),
            source,
        }
    }

    pub(crate) fn missing_field(field: &'static str, context: impl Into<String>) -> Self {
        LaunchError::MissingField {
            field,
            source_description: context.into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn version_not_found_message() {
        let e = LaunchError::VersionNotFound {
            version: "99.99.99".into(),
        };
        assert!(e.to_string().contains("99.99.99"));
    }

    #[test]
    fn sha1_mismatch_message() {
        let e = LaunchError::Sha1Mismatch {
            path: PathBuf::from("/some/file.jar"),
            expected: "aabbcc".into(),
            actual: "ddeeff".into(),
        };
        let s = e.to_string();
        assert!(s.contains("aabbcc"));
        assert!(s.contains("ddeeff"));
        assert!(s.contains("file.jar"));
    }

    #[test]
    fn path_traversal_message() {
        let e = LaunchError::PathTraversal {
            zip: PathBuf::from("evil.zip"),
            entry: "../../../etc/passwd".into(),
        };
        assert!(e.to_string().contains("path traversal"));
    }

    #[test]
    fn extraction_limit_message() {
        let e = LaunchError::ExtractionLimitExceeded {
            zip: PathBuf::from("big.zip"),
            reason: "total size 10 GiB exceeds 2 GiB limit".into(),
        };
        assert!(e.to_string().contains("10 GiB"));
    }

    #[test]
    fn processor_failed_message() {
        let e = LaunchError::ProcessorFailed {
            processor: "net.minecraftforge:binarypatcher:1.0".into(),
            exit_code: 1,
        };
        assert!(e.to_string().contains("exit code 1"));
    }

    #[test]
    fn invalid_state_transition_message() {
        let e = LaunchError::InvalidStateTransition {
            from: "Stopped".into(),
            to: "Stopping".into(),
        };
        assert!(e.to_string().contains("Stopped"));
        assert!(e.to_string().contains("Stopping"));
    }

    #[test]
    fn fs_convenience_constructor() {
        let io_err = std::io::Error::new(std::io::ErrorKind::NotFound, "no such file");
        let e = LaunchError::fs("read", PathBuf::from("/tmp/test.txt"), io_err);
        assert!(e.to_string().contains("read"));
        assert!(e.to_string().contains("test.txt"));
    }

    #[test]
    fn missing_field_convenience_constructor() {
        let e = LaunchError::missing_field("mainClass", "version metadata for 1.20.4");
        assert!(e.to_string().contains("mainClass"));
        assert!(e.to_string().contains("1.20.4"));
    }
}
