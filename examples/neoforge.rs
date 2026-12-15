use open_launcher::{Launcher, LauncherConfig, auth::OfflineAuth, version::Version};
use std::{env, path::PathBuf};
use tokio_util::sync::CancellationToken;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let game_dir = env::var_os("OPEN_LAUNCHER_GAME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));
    let java = env::var("OPEN_LAUNCHER_JAVA_PATH").unwrap_or_else(|_| "java".into());
    let mut launcher = Launcher::new(LauncherConfig {
        game_dir: game_dir.to_string_lossy().into_owned(),
        java_executable: java,
        version: Version {
            minecraft_version: "1.20.2".into(),
            loader: None,
            loader_version: None,
        },
    })
    .await?;

    launcher.set_auth(OfflineAuth::new("Player"));
    let cancel = CancellationToken::new();
    launcher.install_version(cancel.clone()).await?;
    launcher.install_assets(cancel.clone()).await?;
    launcher.install_libraries(cancel).await?;
    let mut game = launcher.launch().await?;
    game.wait().await?;
    Ok(())
}
