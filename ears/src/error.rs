//! The one error type: what happened, for the log, and if somebody on its way knew it, the one plain
//! sentence for the pop-up. Every seam returns it.

use std::borrow::Cow;
use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error(pub String, Option<Cow<'static, str>>);

pub type Result<T> = std::result::Result<T, Error>;

impl Error {
    pub fn new(msg: impl Into<String>) -> Self {
        Error(msg.into(), None)
    }

    /// Give it the sentence for the person: what is missing, in under 40 letters: the pop-up's line
    /// holds some 43. The first one stays, since it was said nearest to the cause.
    pub fn say(mut self, plain: impl Into<Cow<'static, str>>) -> Self {
        self.1.get_or_insert(plain.into());
        self
    }

    /// The sentence for the person, or what happened when nobody said it plainer.
    pub fn plain(&self) -> &str {
        self.1.as_deref().unwrap_or(&self.0)
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::new(e.to_string())
    }
}
