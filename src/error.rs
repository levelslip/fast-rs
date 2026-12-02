use std::fmt;
use std::io;

#[derive(Debug)]
pub enum Error {
    Io(io::Error),
    Http(Box<ureq::Error>),
    Json(serde_json::Error),
    Discovery(String),
    Transfer(String),
    Measurement(String),
    Update(String),
}

pub type Result<T> = std::result::Result<T, Error>;

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => e.fmt(f),
            Self::Http(e) => e.fmt(f),
            Self::Json(e) => e.fmt(f),
            Self::Discovery(msg)
            | Self::Transfer(msg)
            | Self::Measurement(msg)
            | Self::Update(msg) => f.write_str(msg),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(e) => Some(e),
            Self::Http(e) => Some(e.as_ref()),
            Self::Json(e) => Some(e),
            Self::Discovery(_) | Self::Transfer(_) | Self::Measurement(_) | Self::Update(_) => None,
        }
    }
}

impl From<io::Error> for Error {
    fn from(err: io::Error) -> Self {
        Self::Io(err)
    }
}

impl From<ureq::Error> for Error {
    fn from(err: ureq::Error) -> Self {
        Self::Http(Box::new(err))
    }
}

impl From<serde_json::Error> for Error {
    fn from(err: serde_json::Error) -> Self {
        Self::Json(err)
    }
}
