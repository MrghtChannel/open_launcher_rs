# Open Launcher

Documentation: https://mrghtchannel.github.io/open_launcher_rs/

The project is licensed under the MIT License. See [LICENSE](./LICENSE).

Open Launcher is a package to install and launch modded and vanilla Minecraft instances totally automatically with Rust.

## Note about Java

Java is required to run the game. This package does not download a JRE: use the Java installation already available on the computer. Set `OPEN_LAUNCHER_JAVA_PATH` to the absolute path of the executable (for example, `C:\\Program Files\\Java\\jdk-21\\bin\\java.exe`). If it is not set, the launcher runs `java` from the system `PATH`.

The Java executable may be located anywhere. If your launcher lets a user choose it in the UI, pass the selected path to `set_java_executable` before launching:

```rust
launcher.set_java_executable(r"D:\\My Launcher\\Runtime\\Java 21\\bin\\java.exe");
```

## Instances

Use `InstanceManager` to create separate game directories for profiles. The root can be anywhere, and every instance stores its files independently.

```rust
use open_launcher::{instances::InstanceManager, Launcher};

let instances = InstanceManager::new(r"D:\\My Launcher\\Profiles");
let instance = instances.create("Create").await?;

let launcher = Launcher::new(
    instance.path().to_str().unwrap(),
    r"D:\\My Launcher\\Runtime\\Java 21\\bin\\java.exe",
    version,
).await;
```

## Example usage

```rust
use open_launcher::{auth, version, Launcher};
use std::{env, path};

#[tokio::main]
async fn main() {
    let java_path = env::var("OPEN_LAUNCHER_JAVA_PATH").unwrap_or_else(|_| "java".to_string());
    let mut launcher = Launcher::new(
        path::Path::new(env::home_dir().unwrap().as_path())
            .join(".open_launcher")
            .to_str()
            .unwrap(),
        &java_path,
        version::Version {
            minecraft_version: "1.20.2".to_string(),
            loader: None,
            loader_version: None,
        },
    )
    .await;

    launcher.auth(auth::OfflineAuth::new("Player"));
    launcher.custom_resolution(1280, 720);
    // launcher.fullscreen(true);
    // launcher.quick_play("multiplayer", "hypixel.net");

    let mut progress = launcher.on_progress();
    tokio::spawn(async move {
        loop {
            match progress.recv().await {
                Ok(progress) => {
                    println!(
                        "Progress: {} {}/{} ({}%)",
                        progress.task,
                        progress.current,
                        progress.total,
                        match progress.total {
                            0 => 0,
                            _ => (progress.current as f64 / progress.total as f64 * 100.0 * 100.0)
                                .round() as u64,
                        } as f32
                            / 100.0
                    );
                }
                Err(_) => {
                    println!("Progress channel closed");
                    break;
                }
            }
        }
    });

    match launcher.install_version().await {
        Ok(_) => println!("Version installed successfully."),
        Err(e) => println!("An error occurred while installing the version: {}", e),
    };

    match launcher.install_assets().await {
        Ok(_) => println!("Assets installed successfully."),
        Err(e) => println!("An error occurred while installing the assets: {}", e),
    };

    match launcher.install_libraries().await {
        Ok(_) => println!("Libraries installed successfully."),
        Err(e) => println!("An error occurred while installing the libraries: {}", e),
    };

    let mut process = match launcher.launch() {
        Ok(p) => p,
        Err(e) => {
            println!("An error occurred while launching the game: {}", e);
            std::process::exit(1);
        }
    };

    let _ = process.wait();

    println!("Game closed.");
}
```

More examples can be found in the [examples](./examples/) directory.

## authlib-injector

[authlib-injector](https://github.com/yushijinhun/authlib-injector) is a JVM agent that redirects Minecraft's authentication calls to a custom Yggdrasil-compatible server. It is not an authentication provider — it does not log users in or hold tokens. You still supply login credentials via `launcher.auth(...)` as usual; authlib-injector only intercepts the API endpoints at the JVM level.

### How it works

Call `enable_authlib_injector` before `launch`. The method:

1. Fetches the latest version metadata from the official API (`https://authlib-injector.yushi.moe/`).
2. Checks whether a valid cached JAR already exists (SHA-256 verified).
3. Downloads the JAR if absent or outdated, writing to a `.download` temp file first.
4. Verifies SHA-256 before replacing the cached file — a failed download never corrupts the existing JAR.
5. Prepends `-javaagent:<path>=<auth-server>` to the JVM arguments on every subsequent `launch()` call.

The JAR is cached at `<cache_dir>/authlib-injector-<version>.jar`.

### Basic usage

```rust
use open_launcher::{auth, version, Launcher};
use open_launcher::authlib_injector::AuthlibInjectorConfig;
use std::path::PathBuf;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let mut launcher = Launcher::new(
        "/home/user/.my_launcher",
        "/usr/bin/java",
        version::Version {
            minecraft_version: "1.20.2".to_string(),
            loader: None,
            loader_version: None,
        },
    ).await;

    launcher.auth(auth::OfflineAuth::new("Player"));

    launcher.enable_authlib_injector(
        AuthlibInjectorConfig::new(
            PathBuf::from("/home/user/.my_launcher/authlib-injector"),
            "https://authserver.example.com",
        )
    ).await?;

    launcher.install_version().await?;
    launcher.install_assets().await?;
    launcher.install_libraries().await?;

    let mut process = launcher.launch()?;
    process.wait()?;
    Ok(())
}
```

### BMCLAPI mirror

For users in mainland China the official site can be slow. Pass `AuthlibInjectorSource::Bmclapi` to use the community mirror instead. Please review [BMCLAPI's terms of use](https://bmclapidoc.bangbang93.com/) before relying on it.

```rust
use open_launcher::authlib_injector::{AuthlibInjectorConfig, AuthlibInjectorSource};

launcher.enable_authlib_injector(
    AuthlibInjectorConfig::new(cache_dir, "https://authserver.example.com")
        .with_source(AuthlibInjectorSource::Bmclapi)
).await?;
```

You can also pass `AuthlibInjectorSource::Custom(url)` for any other mirror that exposes the same API layout.

## Documentation

The documentation can be found [here](https://docs.rs/open_launcher_rs).

## License

This project is licensed under the MIT License - see the [LICENSE.md](./LICENSE.md) file for details.
