//! ABT's two kinds of failure, matching the Python version: a problem with what
//! was asked (`AbtError` there, exit 2) and a problem with the filesystem
//! (`OSError` there, also exit 2, with a hint that ABT needs root).

use std::fmt;

pub enum Error {
    /// Something about the request: an unknown option, a bad id, a finished transaction.
    Abt(String),
    /// Reading or writing a file failed, usually the root-only state directory.
    Io(std::io::Error),
}

pub type Result<T> = std::result::Result<T, Error>;

/// Shorthand for returning an [`Error::Abt`].
pub fn abt<T>(message: impl Into<String>) -> Result<T> {
    Err(Error::Abt(message.into()))
}

impl From<std::io::Error> for Error {
    fn from(error: std::io::Error) -> Self {
        Error::Io(error)
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Abt(message) => write!(f, "{message}"),
            Error::Io(error) => write!(f, "{error}"),
        }
    }
}
