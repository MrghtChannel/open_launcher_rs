use crate::events::{EventBus, LauncherEvent};
use std::path::PathBuf;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::ChildStderr;
use tokio::process::ChildStdout;

#[derive(Debug, Clone, Default)]
pub struct LogConfig {
    pub log_file: Option<PathBuf>,
}

pub struct LogCapture;

impl LogCapture {
    pub fn start(
        pid: u32,
        stdout: ChildStdout,
        stderr: ChildStderr,
        event_bus: EventBus,
        config: LogConfig,
    ) {
        let bus_out = event_bus.clone();
        let bus_err = event_bus;
        let log_path_out = config.log_file.clone();
        let log_path_err = config.log_file;

        tokio::spawn(async move {
            stream_lines(stdout, pid, false, bus_out, log_path_out).await;
        });

        tokio::spawn(async move {
            stream_lines(stderr, pid, true, bus_err, log_path_err).await;
        });
    }
}

async fn stream_lines<R: tokio::io::AsyncRead + Unpin>(
    reader: R,
    pid: u32,
    is_stderr: bool,
    event_bus: EventBus,
    log_file: Option<PathBuf>,
) {
    let mut lines = BufReader::new(reader).lines();

    let mut file: Option<tokio::fs::File> = None;

    if let Some(ref path) = log_file {
        if let Some(parent) = path.parent() {
            let _ = tokio::fs::create_dir_all(parent).await;
        }
        match tokio::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .await
        {
            Ok(f) => file = Some(f),
            Err(_) => {}
        }
    }

    loop {
        match lines.next_line().await {
            Ok(Some(line)) => {
                if is_stderr {
                    event_bus.emit(LauncherEvent::GameError {
                        pid,
                        line: line.clone(),
                    });
                } else {
                    event_bus.emit(LauncherEvent::GameOutput {
                        pid,
                        line: line.clone(),
                    });
                }

                if let Some(ref mut f) = file {
                    use tokio::io::AsyncWriteExt;
                    let _ = f.write_all(line.as_bytes()).await;
                    let _ = f.write_all(b"\n").await;
                }
            }
            Ok(None) => break,
            Err(_) => break,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::EventBus;

    #[tokio::test]
    async fn log_config_default_has_no_file() {
        let cfg = LogConfig::default();
        assert!(cfg.log_file.is_none());
    }

    #[tokio::test]
    async fn log_capture_events_emitted() {
        use tokio::io::AsyncWriteExt;

        let bus = EventBus::new();
        let mut rx = bus.subscribe();

        let (reader, mut writer) = tokio::io::duplex(1024);

        let bus_clone = bus.clone();
        tokio::spawn(async move {
            stream_lines(reader, 42, false, bus_clone, None).await;
        });

        writer.write_all(b"Hello from Minecraft\n").await.unwrap();
        writer.write_all(b"Another line\n").await.unwrap();
        drop(writer);

        let event1 = tokio::time::timeout(std::time::Duration::from_millis(500), rx.recv())
            .await
            .expect("timeout")
            .unwrap();

        assert!(
            matches!(event1, LauncherEvent::GameOutput { pid: 42, ref line } if line == "Hello from Minecraft"),
            "unexpected event: {event1:?}"
        );
    }

    #[tokio::test]
    async fn log_capture_writes_to_file() {
        use tokio::io::AsyncWriteExt;

        let dir = tempfile::tempdir().unwrap();
        let log_path = dir.path().join("game.log");

        let bus = EventBus::new();
        let (reader, mut writer) = tokio::io::duplex(1024);

        let bus_clone = bus.clone();
        let path = log_path.clone();
        tokio::spawn(async move {
            stream_lines(reader, 1, false, bus_clone, Some(path)).await;
        });

        writer.write_all(b"line one\nline two\n").await.unwrap();
        drop(writer);

        tokio::time::sleep(std::time::Duration::from_millis(100)).await;

        let contents = tokio::fs::read_to_string(&log_path)
            .await
            .unwrap_or_default();
        assert!(contents.contains("line one"), "contents: {contents:?}");
        assert!(contents.contains("line two"), "contents: {contents:?}");
    }
}
