use crate::ast::Pos;
use std::fmt;

pub type Result<T> = std::result::Result<T, Error>;

/// A problem in the source. `code` is stable and shared with figlite, `message` is for humans.
#[derive(Debug, Clone, PartialEq)]
pub struct Error {
    pub code: &'static str,
    pub message: String,
    pub at: Pos,
}

impl Error {
    pub fn new(code: &'static str, message: impl Into<String>, at: Pos) -> Self {
        Self {
            code,
            message: message.into(),
            at,
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Pos(line, column) = self.at;
        write!(f, "{line}:{column}: {} [{}]", self.message, self.code)
    }
}

impl std::error::Error for Error {}
