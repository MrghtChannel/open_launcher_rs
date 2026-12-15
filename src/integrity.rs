use crate::error::LaunchError;
use sha1::Digest as Sha1Digest;
use std::path::Path;
use tokio::{fs, io::AsyncReadExt};

pub async fn sha1_of_file(path: &Path) -> Result<String, LaunchError> {
    let mut file = fs::File::open(path)
        .await
        .map_err(|e| LaunchError::fs("open", path, e))?;
    let mut hasher = sha1::Sha1::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let n = file
            .read(&mut buffer)
            .await
            .map_err(|e| LaunchError::fs("read", path, e))?;
        if n == 0 {
            break;
        }
        hasher.update(&buffer[..n]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

pub async fn sha256_of_file(path: &Path) -> Result<String, LaunchError> {
    let mut file = fs::File::open(path)
        .await
        .map_err(|e| LaunchError::fs("open", path, e))?;
    let mut hasher = sha2::Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let n = file
            .read(&mut buffer)
            .await
            .map_err(|e| LaunchError::fs("read", path, e))?;
        if n == 0 {
            break;
        }
        hasher.update(&buffer[..n]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

pub fn sha1_of_bytes(data: &[u8]) -> String {
    let digest = sha1::Sha1::digest(data);
    format!("{:x}", digest)
}

pub fn sha256_of_bytes(data: &[u8]) -> String {
    let digest = sha2::Sha256::digest(data);
    format!("{:x}", digest)
}

pub async fn verify_sha1(path: &Path, expected: &str) -> Result<(), LaunchError> {
    let actual = sha1_of_file(path).await?;
    if actual != expected.to_lowercase() {
        return Err(LaunchError::Sha1Mismatch {
            path: path.to_path_buf(),
            expected: expected.to_lowercase(),
            actual,
        });
    }
    Ok(())
}

pub async fn verify_sha256(path: &Path, expected: &str) -> Result<(), LaunchError> {
    let actual = sha256_of_file(path).await?;
    if actual != expected.to_lowercase() {
        return Err(LaunchError::Sha256Mismatch {
            path: path.to_path_buf(),
            expected: expected.to_lowercase(),
            actual,
        });
    }
    Ok(())
}

pub fn verify_sha1_bytes(data: &[u8], expected: &str, path: &Path) -> Result<(), LaunchError> {
    let actual = sha1_of_bytes(data);
    if actual != expected.to_lowercase() {
        return Err(LaunchError::Sha1Mismatch {
            path: path.to_path_buf(),
            expected: expected.to_lowercase(),
            actual,
        });
    }
    Ok(())
}

pub fn verify_sha256_bytes(data: &[u8], expected: &str, path: &Path) -> Result<(), LaunchError> {
    let actual = sha256_of_bytes(data);
    if actual != expected.to_lowercase() {
        return Err(LaunchError::Sha256Mismatch {
            path: path.to_path_buf(),
            expected: expected.to_lowercase(),
            actual,
        });
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileStatus {
    Ok,

    Missing,

    Corrupted,
}

pub async fn check_file(
    path: &Path,
    expected_sha1: Option<&str>,
    expected_size: Option<u64>,
) -> FileStatus {
    match fs::metadata(path).await {
        Err(_) => return FileStatus::Missing,
        Ok(meta) => {
            if let Some(size) = expected_size {
                if meta.len() != size {
                    return FileStatus::Corrupted;
                }
            }
        }
    }

    if let Some(hash) = expected_sha1 {
        if hash.len() == 40 {
            match verify_sha1(path, hash).await {
                Ok(()) => {}
                Err(_) => return FileStatus::Corrupted,
            }
        }
    }

    FileStatus::Ok
}

pub async fn is_valid(
    path: &Path,
    expected_sha1: Option<&str>,
    expected_size: Option<u64>,
) -> bool {
    check_file(path, expected_sha1, expected_size).await == FileStatus::Ok
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;
    use tokio::fs;

    #[tokio::test]
    async fn sha1_of_known_content() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("test.txt");
        fs::write(&path, b"hello world").await.unwrap();

        let hash = sha1_of_file(&path).await.unwrap();
        assert_eq!(hash, "2aae6c35c94fcfb415dbe95f408b9ce91ee846ed");
    }

    #[tokio::test]
    async fn sha256_of_known_content() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("test.txt");
        fs::write(&path, b"").await.unwrap();

        let hash = sha256_of_file(&path).await.unwrap();
        assert_eq!(
            hash,
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
    }

    #[test]
    fn sha1_bytes_known() {
        assert_eq!(
            sha1_of_bytes(b""),
            "da39a3ee5e6b4b0d3255bfef95601890afd80709"
        );
    }

    #[tokio::test]
    async fn verify_sha1_ok() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("f.bin");
        fs::write(&path, b"hello world").await.unwrap();
        assert!(
            verify_sha1(&path, "2aae6c35c94fcfb415dbe95f408b9ce91ee846ed")
                .await
                .is_ok()
        );
    }

    #[tokio::test]
    async fn verify_sha1_mismatch() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("f.bin");
        fs::write(&path, b"hello world").await.unwrap();
        let result = verify_sha1(&path, "0000000000000000000000000000000000000000").await;
        assert!(matches!(result, Err(LaunchError::Sha1Mismatch { .. })));
    }

    #[tokio::test]
    async fn check_file_missing() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("nonexistent.jar");
        assert_eq!(check_file(&path, None, None).await, FileStatus::Missing);
    }

    #[tokio::test]
    async fn check_file_ok_no_hash() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("file.bin");
        fs::write(&path, b"data").await.unwrap();
        assert_eq!(check_file(&path, None, None).await, FileStatus::Ok);
    }

    #[tokio::test]
    async fn check_file_size_mismatch() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("file.bin");
        fs::write(&path, b"data").await.unwrap();
        assert_eq!(
            check_file(&path, None, Some(999)).await,
            FileStatus::Corrupted
        );
    }

    #[tokio::test]
    async fn check_file_hash_mismatch() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("file.bin");
        fs::write(&path, b"data").await.unwrap();
        assert_eq!(
            check_file(
                &path,
                Some("0000000000000000000000000000000000000000"),
                None
            )
            .await,
            FileStatus::Corrupted
        );
    }

    #[tokio::test]
    async fn is_valid_true() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("f.bin");
        fs::write(&path, b"hello world").await.unwrap();
        assert!(
            is_valid(
                &path,
                Some("2aae6c35c94fcfb415dbe95f408b9ce91ee846ed"),
                Some(11)
            )
            .await
        );
    }

    #[test]
    fn verify_sha1_bytes_ok() {
        let p = Path::new("/dummy");
        assert!(
            verify_sha1_bytes(
                b"hello world",
                "2aae6c35c94fcfb415dbe95f408b9ce91ee846ed",
                p
            )
            .is_ok()
        );
    }

    #[test]
    fn verify_sha1_bytes_mismatch() {
        let p = Path::new("/dummy");
        let r = verify_sha1_bytes(
            b"hello world",
            "0000000000000000000000000000000000000000",
            p,
        );
        assert!(matches!(r, Err(LaunchError::Sha1Mismatch { .. })));
    }

    #[test]
    fn verify_sha256_bytes_case_insensitive() {
        let p = Path::new("/dummy");
        let upper = "E3B0C44298FC1C149AFBF4C8996FB92427AE41E4649B934CA495991B7852B855";
        assert!(verify_sha256_bytes(b"", upper, p).is_ok());
    }
}
