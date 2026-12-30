//! Backend capability state, separate from Unix socket connectivity.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) enum BackendStatus {
    #[default]
    Disconnected,
    Initializing,
    Ready,
    Failed(String),
}

impl BackendStatus {
    pub(crate) fn label(&self) -> &'static str {
        match self {
            Self::Disconnected => "disconnected",
            Self::Initializing => "initializing",
            Self::Ready => "ready",
            Self::Failed(_) => "failed",
        }
    }

    pub(crate) fn error(&self) -> Option<&str> {
        if let Self::Failed(reason) = self { Some(reason) } else { None }
    }

    pub(crate) fn unavailable_reason(&self) -> Option<&str> {
        match self {
            Self::Ready => None,
            Self::Disconnected => Some("Playback backend disconnected"),
            Self::Initializing => Some("Playback backend initializing"),
            Self::Failed(reason) => Some(reason),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_ready_backend_can_take_playback_commands() {
        assert!(BackendStatus::Disconnected.unavailable_reason().is_some());
        assert!(BackendStatus::Initializing.unavailable_reason().is_some());
        assert_eq!(BackendStatus::Failed("Missing developer token".into()).error(), Some("Missing developer token"));
        assert!(BackendStatus::Ready.unavailable_reason().is_none());
    }
}
