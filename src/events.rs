use tokio::sync::broadcast;

const CHANNEL_CAPACITY: usize = 256;

#[derive(Debug, Clone)]
#[non_exhaustive]
pub enum LauncherEvent {
    DownloadStarted {
        url: String,

        dest: String,

        total_bytes: Option<u64>,
    },

    DownloadProgress {
        url: String,
        dest: String,
        bytes_received: u64,
        total_bytes: Option<u64>,
    },

    DownloadCompleted {
        url: String,
        dest: String,
        total_bytes: u64,
    },

    DownloadFailed {
        url: String,
        dest: String,
        error: String,
    },

    InstallationStarted {
        version: String,
    },

    InstallationProgress {
        version: String,

        phase: String,

        current: u64,

        total: u64,

        item: String,
    },

    InstallationCompleted {
        version: String,
    },

    InstallationFailed {
        version: String,
        error: String,
    },

    GamePreparing {
        version: String,
    },

    GameStarting {
        version: String,

        java: String,
    },

    GameStarted {
        version: String,

        pid: u32,
    },

    GameOutput {
        pid: u32,
        line: String,
    },

    GameError {
        pid: u32,
        line: String,
    },

    GameStopped {
        version: String,
        pid: u32,

        exit_code: Option<i32>,
    },

    GameCrashed {
        version: String,
        pid: u32,
        exit_code: Option<i32>,
    },

    GameFailed {
        version: String,
        error: String,
    },

    OperationCancelled {
        operation: String,

        version: Option<String>,
    },

    OperationFailed {
        operation: String,
        error: String,
    },
}

#[derive(Clone, Debug)]
pub struct EventBus {
    sender: broadcast::Sender<LauncherEvent>,
}

impl EventBus {
    pub fn new() -> Self {
        let (sender, _) = broadcast::channel(CHANNEL_CAPACITY);
        Self { sender }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<LauncherEvent> {
        self.sender.subscribe()
    }

    pub fn emit(&self, event: LauncherEvent) {
        let _ = self.sender.send(event);
    }

    pub fn receiver_count(&self) -> usize {
        self.sender.receiver_count()
    }
}

impl Default for EventBus {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn emit_and_receive_event() {
        let bus = EventBus::new();
        let mut rx = bus.subscribe();

        bus.emit(LauncherEvent::InstallationStarted {
            version: "1.20.4".into(),
        });

        let event = rx.recv().await.unwrap();
        matches!(
            event,
            LauncherEvent::InstallationStarted { version } if version == "1.20.4"
        );
    }

    #[tokio::test]
    async fn no_subscribers_does_not_panic() {
        let bus = EventBus::new();

        bus.emit(LauncherEvent::OperationCancelled {
            operation: "test".into(),
            version: None,
        });
    }

    #[tokio::test]
    async fn multiple_subscribers_all_receive() {
        let bus = EventBus::new();
        let mut rx1 = bus.subscribe();
        let mut rx2 = bus.subscribe();

        bus.emit(LauncherEvent::GameStarted {
            version: "1.20.4".into(),
            pid: 12345,
        });

        let e1 = rx1.recv().await.unwrap();
        let e2 = rx2.recv().await.unwrap();

        assert!(matches!(e1, LauncherEvent::GameStarted { pid: 12345, .. }));
        assert!(matches!(e2, LauncherEvent::GameStarted { pid: 12345, .. }));
    }

    #[tokio::test]
    async fn receiver_count() {
        let bus = EventBus::new();
        assert_eq!(bus.receiver_count(), 0);
        let _r1 = bus.subscribe();
        assert_eq!(bus.receiver_count(), 1);
        let _r2 = bus.subscribe();
        assert_eq!(bus.receiver_count(), 2);
    }

    #[test]
    fn event_bus_is_send_sync() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<EventBus>();
    }

    #[test]
    fn launcher_event_is_clone() {
        let e = LauncherEvent::DownloadProgress {
            url: "https://example.com".into(),
            dest: "/tmp/file".into(),
            bytes_received: 100,
            total_bytes: Some(1000),
        };
        let _ = e.clone();
    }
}
