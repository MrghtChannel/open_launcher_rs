# Getting started

Add the crate to your project and enable Tokio's multithreaded runtime and macros. The library uses the Java executable supplied by your application; it does not install Java.

```rust,no_run
use open_launcher::{Launcher, LauncherConfig, version::Version};
use open_launcher::auth::OfflineAuth;
use tokio_util::sync::CancellationToken;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut launcher = Launcher::new(LauncherConfig {
        game_dir: "./game".into(),
        java_executable: "java".into(),
        version: Version {
            minecraft_version: "1.20.4".into(),
            loader: None,
            loader_version: None,
        },
    }).await?;
    launcher.set_auth(OfflineAuth::new("Player"));
    let cancel = CancellationToken::new();
    launcher.install_version(cancel.clone()).await?;
    launcher.install_assets(cancel.clone()).await?;
    launcher.install_libraries(cancel).await?;
    let mut game = launcher.launch().await?;
    game.wait().await?;
    Ok(())
}
```

Subscribe to progress and runtime events with `Launcher::subscribe`. Pass a shared `CancellationToken` to stop an installation operation.
