//! The one error type that crosses the wire.

use deskside_core::protocol::{FailKind, Outcome};

/// Why a request did not succeed, in words that make sense to Claude, the
/// helper and the friend.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fail {
    pub kind: FailKind,
    pub message: String,
}

pub type Result<T> = std::result::Result<T, Fail>;

impl Fail {
    pub fn new(kind: FailKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
        }
    }

    pub fn error(message: impl Into<String>) -> Self {
        Self::new(FailKind::Error, message)
    }

    pub fn not_found(message: impl Into<String>) -> Self {
        Self::new(FailKind::NotFound, message)
    }

    /// Describes an I/O error together with the path it happened on.
    pub fn io(path: &std::path::Path, error: &std::io::Error) -> Self {
        let shown = path.display();
        match error.kind() {
            std::io::ErrorKind::NotFound => Self::not_found(format!("{shown} does not exist")),
            std::io::ErrorKind::PermissionDenied => Self::error(format!(
                "Windows refused access to {shown}. It may be open in another program, read-only, or need administrator rights."
            )),
            _ if error.raw_os_error() == Some(32) => Self::error(format!(
                "{shown} is in use by another program. Close that program and try again."
            )),
            _ => Self::error(format!("{shown}: {error}")),
        }
    }
}

impl std::fmt::Display for Fail {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Fail {}

impl From<Fail> for Outcome {
    fn from(fail: Fail) -> Self {
        Self::Failed {
            kind: fail.kind,
            message: fail.message,
        }
    }
}
