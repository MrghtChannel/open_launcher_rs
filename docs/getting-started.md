# Getting started

Open Launcher RS installs a Minecraft version's metadata, client JAR, assets, and libraries, then builds and starts the Java command. The caller chooses the game directory, Java executable, Minecraft version, loader, and authentication data.

## Prerequisites

Add `open_launcher` to your Cargo dependencies and enable Tokio's multithreaded runtime and macros. The application must provide an installed Java executable compatible with the selected Minecraft version.

Pass the Java executable path in `LauncherConfig.java_executable`; `OPEN_LAUNCHER_JAVA_PATH` is a convention used by the examples, not read automatically by the library. You can change the path later with `set_java_executable`. The library does not search for or download a JRE.

```rust,no_run
use open_launcher::{Launcher, LauncherConfig, version::Version};
use open_launcher::auth::OfflineAuth;
use tokio_util::sync::CancellationToken;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut launcher = Launcher::new(LauncherConfig {
        game_dir: "./game".into(),
        java_executable: std::env::var("OPEN_LAUNCHER_JAVA_PATH").unwrap_or_else(|_| "java".into()),
        version: Version {
            minecraft_version: "1.20.4".into(),
            loader: None,
            loader_version: None,
        },
    }).await?;
    launcher.set_auth(OfflineAuth::new("Player"));
    let cancel = CancellationToken::new();
    // Install metadata, client JAR, and any selected loader profile.
    launcher.install_version(cancel.clone()).await?;
    // Assets and libraries are separate operations.
    launcher.install_assets(cancel.clone()).await?;
    launcher.install_libraries(cancel).await?;
    let mut game = launcher.launch().await?;
    game.wait().await?;
    Ok(())
}
```

Subscribe to progress and runtime events with `Launcher::subscribe`. Pass a shared `CancellationToken` to stop an installation operation.

## Separate instances

`InstanceManager` creates independent game directories under a root you choose. Pass each instance directory as `LauncherConfig.game_dir`:

```rust,no_run
use open_launcher::instances::InstanceManager;

# async fn example() -> Result<(), Box<dyn std::error::Error>> {
let manager = InstanceManager::new("./profiles");
let instance = manager.create("Create").await?;
let game_dir = instance.path().to_string_lossy().into_owned();
# let _ = game_dir;
# Ok(())
# }
```

Instance names are single directory names; path separators and traversal components are rejected.

## Configuring arguments and display

`add_jvm_arg` appends an additional JVM argument. `add_game_arg` appends a game argument. `set_resolution`, `set_fullscreen`, and `set_demo_mode` configure supported launch features. `set_quick_play` accepts `path`, `singleplayer`, `multiplayer`, or `realms` as its mode. Use `set_auth` to provide the `Auth` value that the game command will receive.

`OfflineAuth::new("Player")` creates deterministic offline-mode data for local testing. It is not a Microsoft or Mojang login flow. Production applications are responsible for obtaining and passing valid credentials.

## What installation does

`install_version` resolves version metadata from Mojang when it is not already present, downloads the client artifact, and prepares any configured mod-loader profile. `install_assets` reads the asset index and retrieves missing or invalid asset objects. `install_libraries` resolves libraries for the current OS, downloads artifacts, extracts native libraries, and runs supported Forge or NeoForge processors. Call these operations with a shared cancellation token and check each returned error before proceeding.

The main version manifest and metadata are fetched from Mojang. Mod-loader Maven artifacts are fetched from the configured upstream repositories in the library implementation. The library does not provide a mirror-selection API for all of these endpoints.
