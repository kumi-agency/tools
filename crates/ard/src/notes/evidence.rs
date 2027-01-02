use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

use super::snapshot::Print;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Evidence {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edit: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<Run>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Run {
    pub number: u64,
    pub dir: String,
    pub ended_at_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<Code>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Code {
    pub commit: String,
    pub changed: BTreeMap<String, String>,
}

impl Code {
    pub fn print(content: &[u8]) -> String {
        Print::of([content].into_iter()).into()
    }
}

pub trait Witness {
    fn edit_missing_in(&self, file: &Path) -> Option<String>;
    fn doubt(&self, evidence: &Evidence, file: &Path) -> Option<String>;
}

impl Evidence {
    pub fn is_empty(&self) -> bool {
        self.edit.is_none() && self.run.is_none()
    }

    pub fn told(mut self) -> Self {
        if let Some(run) = &mut self.run {
            run.code = None;
        }
        self
    }
}
