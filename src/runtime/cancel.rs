pub use tokio_util::sync::CancellationToken;

pub fn new_token() -> CancellationToken {
    CancellationToken::new()
}

pub struct CancelOnDrop(CancellationToken);

impl CancelOnDrop {
    pub fn new(token: CancellationToken) -> Self {
        Self(token)
    }

    pub fn disarm(self) -> CancellationToken {
        let token = self.0.clone();
        std::mem::forget(self);
        token
    }

    pub fn token(&self) -> &CancellationToken {
        &self.0
    }
}

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0.cancel();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_token_not_cancelled() {
        let t = new_token();
        assert!(!t.is_cancelled());
    }

    #[test]
    fn cancel_on_drop_cancels() {
        let token = new_token();
        let child = token.child_token();
        {
            let _guard = CancelOnDrop::new(token.clone());
            assert!(!child.is_cancelled());
        }
        assert!(child.is_cancelled());
    }

    #[test]
    fn cancel_on_drop_disarm_does_not_cancel() {
        let token = new_token();
        let child = token.child_token();
        let guard = CancelOnDrop::new(token.clone());
        guard.disarm();
        assert!(!child.is_cancelled());
    }

    #[test]
    fn child_token_cancelled_by_parent() {
        let parent = new_token();
        let child = parent.child_token();
        parent.cancel();
        assert!(child.is_cancelled());
    }
}
