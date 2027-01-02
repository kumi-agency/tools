use serde::Serialize;
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Code {
    Usage,
    Unavailable,
    GrantPermission,
    ChooseTarget,
    Internal,
    RefreshView,
    NeedsHeaded,
    Unsupported,
    CheckEffect,
    Timeout,
    WaitHuman,
    HandoffClosed,
}

impl Code {
    pub fn exit(self) -> u8 {
        match self {
            Self::Usage
            | Self::Unavailable
            | Self::GrantPermission
            | Self::ChooseTarget
            | Self::Internal => 125,
            Self::RefreshView
            | Self::NeedsHeaded
            | Self::Unsupported
            | Self::CheckEffect
            | Self::HandoffClosed => 1,
            Self::Timeout => 124,
            Self::WaitHuman => 75,
        }
    }

    pub fn delivery(self) -> Delivery {
        match self {
            Self::CheckEffect | Self::Timeout => Delivery::Unverified,
            _ => Delivery::NotDelivered,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Delivery {
    NotDelivered,
    Unverified,
    Delivered,
}

impl Delivery {
    pub fn name(self) -> &'static str {
        match self {
            Self::NotDelivered => "not delivered",
            Self::Unverified => "unverified",
            Self::Delivered => "delivered",
        }
    }

    pub fn retry(self) -> &'static str {
        match self {
            Self::NotDelivered => "safe",
            Self::Unverified | Self::Delivered => "unsafe",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Failure {
    pub code: Code,
    pub message: String,
    pub next: Option<String>,
    pub backend: Option<Value>,
}

impl Failure {
    pub fn new(code: Code, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            next: None,
            backend: None,
        }
    }

    pub fn next(mut self, next: impl Into<String>) -> Self {
        self.next = Some(next.into());
        self
    }

    pub fn with_answer(mut self, answer: Value) -> Self {
        self.backend = Some(answer);
        self
    }
}

impl From<ard::model::Error> for Failure {
    fn from(error: ard::model::Error) -> Self {
        let code = match error.code {
            ard::model::ErrorCode::Usage => Code::Usage,
            _ => Code::Internal,
        };
        Self::new(code, error.message)
    }
}

pub fn io(what: &str) -> impl Fn(std::io::Error) -> Failure + '_ {
    move |error| Failure::new(Code::Internal, format!("cannot {what}: {error}"))
}
