# Downloads and file integrity

The public `download` module exposes `DownloadManager`, `DownloadConfig`, and `DownloadTask`. A manager owns one reusable Reqwest client, limits concurrent requests, writes into a `.part` file, checks configured size and hashes, and renames a completed file into place.

```rust,no_run
use open_launcher::download::{DownloadConfig, DownloadManager, DownloadTask};
use open_launcher::runtime::CancellationToken;
use std::{path::PathBuf, sync::Arc};

# async fn example() -> Result<(), open_launcher::LaunchError> {
let manager = DownloadManager::new(DownloadConfig::default())?;
let task = DownloadTask::new("https://example.invalid/file", PathBuf::from("cache/file"))
    .with_size(100)
    .with_sha256("aabbcc");
let cancel = CancellationToken::new();
manager.download_one(task, cancel, Arc::new(|progress| {
    println!("{} bytes received", progress.bytes_received);
})).await?;
# Ok(())
# }
```

For real SHA-256 checks provide the complete 64-character digest; the example string above only illustrates the builder and will fail verification. Download retries cover transient network errors and selected HTTP statuses. Cancellation is cooperative and cleans up the partial file. HTTP Range resume is not implemented.

The public `integrity` module provides streaming file hashing (`sha1_of_file`, `sha256_of_file`), byte-slice hashing, verification, and `check_file`. `check_file` currently accepts an optional SHA-1 and size. For manifest records, use the manifest verification API, which honors each record's declared hash algorithm.
