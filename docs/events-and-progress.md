# Events and progress

`Launcher::subscribe()` subscribes to a shared Tokio broadcast channel. Events are typed `LauncherEvent` values and can be consumed without a UI-framework dependency. Subscribe before calling install or launch methods if the first event matters.

Event families currently exposed by the crate:

| Family | Variants | Payload examples |
| --- | --- | --- |
| Downloads | `DownloadStarted`, `DownloadProgress`, `DownloadCompleted`, `DownloadFailed` | URL, destination, bytes |
| Installation | `InstallationStarted`, `InstallationProgress`, `InstallationCompleted`, `InstallationFailed` | version, phase, item, counts |
| Runtime | `GamePreparing`, `GameStarting`, `GameStarted`, `GameOutput`, `GameError`, `GameStopped`, `GameCrashed`, `GameFailed` | version, PID, output line, exit code |
| Operations | `OperationCancelled`, `OperationFailed` | operation name and error |

The channel has capacity 256. A receiver may lag if it does not drain events quickly; handle `tokio::sync::broadcast::error::RecvError::Lagged` and continue receiving. Event publication is best-effort: a send with no active receivers is ignored.

The current process log capture emits stdout as `GameOutput` and stderr as `GameError`. A `LogConfig` exists in the runtime module, but `Launcher::launch` currently starts capture with default settings, so applications cannot yet configure a log file through `Launcher`.
