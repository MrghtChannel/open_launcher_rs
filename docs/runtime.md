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

## Lifecycle and output events

`Launcher::subscribe` returns a Tokio broadcast receiver. Subscribe before starting an operation to observe its initial events. The receiver has a finite buffer; if it falls behind, Tokio may report that messages were missed, so consumers should handle `Lagged` and `Closed` errors.

```rust,no_run
use open_launcher::{Launcher, LauncherEvent};

# async fn example(launcher: &Launcher) {
let mut events = launcher.subscribe();
tokio::spawn(async move {
    while let Ok(event) = events.recv().await {
        match event {
            LauncherEvent::GameOutput { pid, line } => println!("{pid} stdout: {line}"),
            LauncherEvent::GameError { pid, line } => eprintln!("{pid} stderr: {line}"),
            _ => {}
        }
    }
});
# }
```

Runtime events include preparation, starting, started, stdout/stderr lines, stopped, crashed, and failed states. `GameHandle::state` returns the current snapshot and `pid` returns the child process ID. `wait` consumes the child handle once and returns the optional exit code. On Unix, `stop` sends SIGTERM; on Windows it uses forced termination because there is no equivalent graceful signal in this implementation.

## Process ownership limits

Keep the `GameHandle` alive while you need to observe or control the process. Dropping it requests child termination. The API prevents orphaning the direct Java child, but it does not manage unrelated processes launched by the game.
