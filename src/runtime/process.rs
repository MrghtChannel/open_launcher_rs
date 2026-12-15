use crate::error::LaunchError;
use crate::events::{EventBus, LauncherEvent};
use crate::runtime::game_state::{GameState, StateMachine};
use crate::runtime::logs::{LogCapture, LogConfig};
use std::path::Path;
use std::sync::{Arc, Mutex};
use tokio::process::{Child, Command};

pub struct GameHandle {
    pid: u32,
    child: Option<Child>,
    state: Arc<Mutex<StateMachine>>,
    event_bus: EventBus,
    version_id: String,
}

impl GameHandle {
    pub(crate) async fn spawn(
        java: &Path,
        args: Vec<String>,
        work_dir: &Path,
        version_id: String,
        event_bus: EventBus,
    ) -> Result<Self, LaunchError> {
        let state = Arc::new(Mutex::new(StateMachine::new()));

        {
            let mut sm = state.lock().expect("state mutex poisoned");
            sm.transition(GameState::Preparing).map_err(|e| e)?;
            sm.transition(GameState::Starting).map_err(|e| e)?;
        }

        event_bus.emit(LauncherEvent::GamePreparing {
            version: version_id.clone(),
        });

        let mut command = Command::new(java);
        command
            .args(&args)
            .current_dir(work_dir)
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .stdin(std::process::Stdio::null());

        let mut child = command.spawn().map_err(|e| LaunchError::ProcessSpawn {
            executable: java.to_path_buf(),
            source: e,
        })?;

        let pid = child.id().unwrap_or(0);

        let stdout = child
            .stdout
            .take()
            .expect("stdout was set to piped but was not available");
        let stderr = child
            .stderr
            .take()
            .expect("stderr was set to piped but was not available");

        {
            let mut sm = state.lock().expect("state mutex poisoned");
            sm.transition(GameState::Running)?;
        }

        event_bus.emit(LauncherEvent::GameStarted {
            version: version_id.clone(),
            pid,
        });

        LogCapture::start(pid, stdout, stderr, event_bus.clone(), LogConfig::default());

        Ok(GameHandle {
            pid,
            child: Some(child),
            state,
            event_bus,
            version_id,
        })
    }

    pub fn pid(&self) -> u32 {
        self.pid
    }

    pub fn state(&self) -> GameState {
        self.state
            .lock()
            .expect("state mutex poisoned")
            .current()
            .clone()
    }

    pub async fn wait(&mut self) -> Result<Option<i32>, LaunchError> {
        let child = match self.child.take() {
            Some(c) => c,
            None => {
                return Ok(self.exit_code_from_state());
            }
        };

        let pid = self.pid;
        let version = self.version_id.clone();
        let state = Arc::clone(&self.state);
        let bus = self.event_bus.clone();

        let exit_status = child
            .wait_with_output()
            .await
            .map_err(|e| LaunchError::ProcessStop { pid, source: e })?;

        let code = exit_status.status.code();
        let success = exit_status.status.success();

        let next_state = if success {
            GameState::Stopped {
                exit_code: code.unwrap_or(0),
            }
        } else {
            GameState::Crashed { exit_code: code }
        };

        {
            let mut sm = state.lock().expect("state mutex poisoned");

            let current = sm.current().clone();
            if !current.is_terminal() {
                if sm.transition(next_state.clone()).is_err() {
                    sm.force(next_state.clone());
                }
            }
        }

        if success {
            bus.emit(LauncherEvent::GameStopped {
                version,
                pid,
                exit_code: code,
            });
        } else {
            bus.emit(LauncherEvent::GameCrashed {
                version,
                pid,
                exit_code: code,
            });
        }

        Ok(code)
    }

    pub async fn stop(&mut self) -> Result<(), LaunchError> {
        {
            let mut sm = self.state.lock().expect("state mutex poisoned");
            if sm.current().is_terminal() {
                return Ok(());
            }

            let _ = sm.transition(GameState::Stopping);
        }

        #[cfg(unix)]
        if let Some(ref child) = self.child {
            if let Some(pid) = child.id() {
                unsafe {
                    libc::kill(pid as libc::pid_t, libc::SIGTERM);
                }
            }
        }

        #[cfg(windows)]
        {
            self.kill().await?;
        }

        Ok(())
    }

    pub async fn kill(&mut self) -> Result<(), LaunchError> {
        {
            let mut sm = self.state.lock().expect("state mutex poisoned");
            if sm.current().is_terminal() {
                return Ok(());
            }
            sm.force(GameState::Stopping);
        }

        if let Some(ref mut child) = self.child {
            child.kill().await.map_err(|e| LaunchError::ProcessStop {
                pid: self.pid,
                source: e,
            })?;
        }

        Ok(())
    }

    fn exit_code_from_state(&self) -> Option<i32> {
        match self.state.lock().expect("state mutex poisoned").current() {
            GameState::Stopped { exit_code } => Some(*exit_code),
            GameState::Crashed { exit_code } => *exit_code,
            _ => None,
        }
    }
}

impl Drop for GameHandle {
    fn drop(&mut self) {
        if let Some(ref mut child) = self.child {
            let _ = child.start_kill();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::EventBus;
    use std::path::PathBuf;

    #[tokio::test]
    async fn spawn_and_wait_true_command() {
        #[cfg(unix)]
        let (prog, args) = ("sh", vec!["-c".to_string(), "exit 0".to_string()]);
        #[cfg(windows)]
        let (prog, args) = ("cmd", vec!["/C".to_string(), "exit 0".to_string()]);

        let bus = EventBus::new();
        let dir = tempfile::tempdir().unwrap();

        let mut handle = GameHandle::spawn(Path::new(prog), args, dir.path(), "1.20.4".into(), bus)
            .await
            .unwrap();

        let code = handle.wait().await.unwrap();
        assert_eq!(code, Some(0));
        assert!(matches!(
            handle.state(),
            GameState::Stopped { exit_code: 0 }
        ));
    }

    #[tokio::test]
    async fn spawn_and_wait_exit_1() {
        #[cfg(unix)]
        let (prog, args) = ("sh", vec!["-c".to_string(), "exit 1".to_string()]);
        #[cfg(windows)]
        let (prog, args) = ("cmd", vec!["/C".to_string(), "exit 1".to_string()]);

        let bus = EventBus::new();
        let dir = tempfile::tempdir().unwrap();

        let mut handle = GameHandle::spawn(Path::new(prog), args, dir.path(), "1.20.4".into(), bus)
            .await
            .unwrap();

        let code = handle.wait().await.unwrap();
        assert_eq!(code, Some(1));
        assert!(matches!(
            handle.state(),
            GameState::Crashed { exit_code: Some(1) }
        ));
    }

    #[tokio::test]
    async fn spawn_nonexistent_executable_errors() {
        let bus = EventBus::new();
        let dir = tempfile::tempdir().unwrap();
        let result = GameHandle::spawn(
            Path::new("/nonexistent/java"),
            vec![],
            dir.path(),
            "1.20.4".into(),
            bus,
        )
        .await;
        assert!(
            matches!(result, Err(LaunchError::ProcessSpawn { .. })),
            "expected ProcessSpawn error"
        );
    }

    #[tokio::test]
    async fn game_started_event_emitted() {
        #[cfg(unix)]
        let (prog, args) = ("sh", vec!["-c".to_string(), "exit 0".to_string()]);
        #[cfg(windows)]
        let (prog, args) = ("cmd", vec!["/C".to_string(), "exit 0".to_string()]);

        let bus = EventBus::new();
        let mut rx = bus.subscribe();
        let dir = tempfile::tempdir().unwrap();

        let mut handle = GameHandle::spawn(Path::new(prog), args, dir.path(), "1.20.4".into(), bus)
            .await
            .unwrap();

        handle.wait().await.unwrap();

        let mut found_started = false;
        while let Ok(event) = rx.try_recv() {
            if matches!(event, LauncherEvent::GameStarted { .. }) {
                found_started = true;
            }
        }
        assert!(found_started, "GameStarted event was not emitted");
    }
}
