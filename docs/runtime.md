# Runtime

The runtime starts the configured Java executable as a child process, streams stdout and stderr into launcher events, and exposes a `GameHandle` for state inspection and process control.

```rust,no_run
# async fn example(launcher: &open_launcher::Launcher) -> Result<(), open_launcher::LaunchError> {
let mut game = launcher.launch().await?;
println!("Minecraft PID: {}", game.pid());
game.wait().await?;
# Ok(())
# }
```

Use `GameHandle::stop` for a graceful shutdown request where supported, or `kill` for forced termination. Dropping an active handle requests child-process termination.
