use crate::error::LaunchError;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum GameState {
    Idle,

    Preparing,

    Starting,

    Running,

    Stopping,

    Stopped { exit_code: i32 },

    Crashed { exit_code: Option<i32> },

    Failed { reason: String },
}

impl GameState {
    pub fn name(&self) -> &'static str {
        match self {
            Self::Idle => "Idle",
            Self::Preparing => "Preparing",
            Self::Starting => "Starting",
            Self::Running => "Running",
            Self::Stopping => "Stopping",
            Self::Stopped { .. } => "Stopped",
            Self::Crashed { .. } => "Crashed",
            Self::Failed { .. } => "Failed",
        }
    }

    pub fn is_active(&self) -> bool {
        matches!(self, Self::Running | Self::Stopping | Self::Starting)
    }

    pub fn is_terminal(&self) -> bool {
        matches!(
            self,
            Self::Stopped { .. } | Self::Crashed { .. } | Self::Failed { .. }
        )
    }
}

impl std::fmt::Display for GameState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Stopped { exit_code } => write!(f, "Stopped({})", exit_code),
            Self::Crashed { exit_code } => write!(f, "Crashed({:?})", exit_code),
            Self::Failed { reason } => write!(f, "Failed({})", reason),
            other => write!(f, "{}", other.name()),
        }
    }
}

pub fn validate_transition(from: &GameState, to: &GameState) -> Result<(), LaunchError> {
    let allowed = match from {
        GameState::Idle => matches!(to, GameState::Preparing),
        GameState::Preparing => matches!(to, GameState::Starting | GameState::Failed { .. }),
        GameState::Starting => matches!(
            to,
            GameState::Running | GameState::Crashed { .. } | GameState::Failed { .. }
        ),
        GameState::Running => matches!(
            to,
            GameState::Stopping | GameState::Crashed { .. } | GameState::Stopped { .. }
        ),
        GameState::Stopping => matches!(to, GameState::Stopped { .. } | GameState::Crashed { .. }),

        GameState::Stopped { .. } | GameState::Crashed { .. } | GameState::Failed { .. } => false,
    };

    if allowed {
        Ok(())
    } else {
        Err(LaunchError::InvalidStateTransition {
            from: from.name().into(),
            to: to.name().into(),
        })
    }
}

#[derive(Debug)]
pub struct StateMachine {
    state: GameState,
}

impl StateMachine {
    pub fn new() -> Self {
        Self {
            state: GameState::Idle,
        }
    }

    pub fn current(&self) -> &GameState {
        &self.state
    }

    pub fn transition(&mut self, to: GameState) -> Result<GameState, LaunchError> {
        validate_transition(&self.state, &to)?;
        let previous = std::mem::replace(&mut self.state, to);
        Ok(previous)
    }

    pub(crate) fn force(&mut self, to: GameState) {
        self.state = to;
    }
}

impl Default for StateMachine {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn idle_to_preparing() {
        let mut sm = StateMachine::new();
        sm.transition(GameState::Preparing).unwrap();
        assert_eq!(sm.current(), &GameState::Preparing);
    }

    #[test]
    fn full_happy_path() {
        let mut sm = StateMachine::new();
        sm.transition(GameState::Preparing).unwrap();
        sm.transition(GameState::Starting).unwrap();
        sm.transition(GameState::Running).unwrap();
        sm.transition(GameState::Stopping).unwrap();
        sm.transition(GameState::Stopped { exit_code: 0 }).unwrap();
        assert!(sm.current().is_terminal());
    }

    #[test]
    fn crash_from_running() {
        let mut sm = StateMachine::new();
        sm.transition(GameState::Preparing).unwrap();
        sm.transition(GameState::Starting).unwrap();
        sm.transition(GameState::Running).unwrap();
        sm.transition(GameState::Crashed { exit_code: Some(1) })
            .unwrap();
        assert!(sm.current().is_terminal());
    }

    #[test]
    fn invalid_transition_stopped_to_stopping() {
        let mut sm = StateMachine::new();
        sm.transition(GameState::Preparing).unwrap();
        sm.transition(GameState::Starting).unwrap();
        sm.transition(GameState::Running).unwrap();
        sm.transition(GameState::Stopped { exit_code: 0 }).unwrap();

        let result = sm.transition(GameState::Stopping);
        assert!(
            matches!(result, Err(LaunchError::InvalidStateTransition { .. })),
            "expected InvalidStateTransition, got {result:?}"
        );
    }

    #[test]
    fn invalid_transition_idle_to_running() {
        let mut sm = StateMachine::new();
        let result = sm.transition(GameState::Running);
        assert!(matches!(
            result,
            Err(LaunchError::InvalidStateTransition { .. })
        ));
    }

    #[test]
    fn terminal_states_cannot_transition() {
        for terminal in [
            GameState::Stopped { exit_code: 0 },
            GameState::Crashed { exit_code: None },
            GameState::Failed {
                reason: "oops".into(),
            },
        ] {
            let mut sm = StateMachine::new();
            sm.force(terminal);
            assert!(sm.transition(GameState::Preparing).is_err());
        }
    }

    #[test]
    fn is_active_states() {
        assert!(!GameState::Idle.is_active());
        assert!(!GameState::Preparing.is_active());
        assert!(GameState::Starting.is_active());
        assert!(GameState::Running.is_active());
        assert!(GameState::Stopping.is_active());
        assert!(!GameState::Stopped { exit_code: 0 }.is_active());
    }

    #[test]
    fn display_states() {
        assert_eq!(GameState::Idle.to_string(), "Idle");
        assert_eq!(
            GameState::Stopped { exit_code: 42 }.to_string(),
            "Stopped(42)"
        );
    }
}
