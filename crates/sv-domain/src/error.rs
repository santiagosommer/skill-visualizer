use serde_json::Value;
use std::fmt;

#[derive(Debug, Clone, PartialEq)]
pub struct Fail {
    pub message: String,
    pub status: Option<u16>,
    pub code: Option<String>,
    pub current: Option<Value>,
}

pub type Outcome<T> = Result<T, Fail>;

impl Fail {
    pub fn new(message: impl Into<String>, status: u16) -> Self {
        Fail {
            message: message.into(),
            status: Some(status),
            code: None,
            current: None,
        }
    }

    pub fn coded(message: impl Into<String>, status: u16, code: &str) -> Self {
        Fail {
            message: message.into(),
            status: Some(status),
            code: Some(code.into()),
            current: None,
        }
    }

    pub fn bad(message: impl Into<String>) -> Self {
        Fail::new(message, 400)
    }

    pub fn system(code: &str, message: impl Into<String>) -> Self {
        Fail {
            message: message.into(),
            status: None,
            code: Some(code.into()),
            current: None,
        }
    }

    pub fn with_current(mut self, current: Value) -> Self {
        self.current = Some(current);
        self
    }

    pub fn is_code(&self, code: &str) -> bool {
        self.code.as_deref() == Some(code)
    }
}

impl fmt::Display for Fail {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Fail {}
