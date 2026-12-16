# authlib-injector

[authlib-injector](https://github.com/yushijinhun/authlib-injector) is an optional JVM agent that routes Minecraft authentication API calls to a Yggdrasil-compatible server. It does not authenticate users or issue tokens. The application still supplies credentials to `Launcher::set_auth`.

Configure the cache directory and auth server, then enable the agent before launching:

```rust,no_run
use open_launcher::authlib_injector::AuthlibInjectorConfig;
use std::path::PathBuf;

# async fn example(launcher: &mut open_launcher::Launcher) -> Result<(), Box<dyn std::error::Error>> {
let config = AuthlibInjectorConfig::new(
    PathBuf::from("./cache/authlib-injector"),
    "https://authserver.example.com",
);
launcher.enable_authlib_injector(config).await?;
# Ok(())
# }
```

The library checks cached and downloaded artifacts using SHA-256 and writes downloads through a temporary file before replacing the cache entry. The default source is the official authlib-injector service; BMCLAPI and custom compatible sources are also available. Check a mirror's terms before using it.
