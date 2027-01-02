mod desktop;
mod device;
mod program;

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::failure::{Code, Delivery, Failure};
use crate::screen::{Node, Screen};

pub use desktop::Desktop;
pub use device::Device;
pub use program::{Program, State};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Target {
    pub id: String,
    pub name: String,
    pub title: String,
}

impl Target {
    pub fn kind(&self) -> &str {
        self.id.split_once(':').map_or("", |(kind, _)| kind)
    }

    pub fn own_id(&self) -> &str {
        self.id.split_once(':').map_or(&self.id, |(_, id)| id)
    }

    pub fn is_desktop(&self) -> bool {
        self.kind() == "desktop"
    }

    pub fn text(&self) -> String {
        match self.title.is_empty() {
            true => format!("{} {}", self.id, self.name),
            false => format!(
                "{} {} {}",
                self.id,
                self.name,
                crate::screen::quoted(&self.title)
            ),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum Direction {
    Up,
    Down,
    Left,
    Right,
}

impl Direction {
    pub fn name(self) -> &'static str {
        match self {
            Self::Up => "up",
            Self::Down => "down",
            Self::Left => "left",
            Self::Right => "right",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Click,
    Type {
        text: String,
        clear: bool,
    },
    Key(String),
    Scroll {
        direction: Direction,
        amount: Option<u32>,
    },
}

pub trait Backend {
    fn program(&self) -> &Program;
    fn has(&self, target: &Target) -> bool;
    fn state(&self) -> Result<State, Failure>;
    fn targets(&self) -> Result<Vec<Target>, Failure>;
    fn read(&self, target: &Target) -> Result<Screen, Failure>;
    fn act(
        &self,
        target: &Target,
        action: &Action,
        node: Option<&Node>,
        is_headed: bool,
    ) -> Result<Delivery, Failure>;
    fn picture(&self, target: &Target, path: &Path) -> Result<(), Failure>;
    fn show_to_person(&self, target: &Target) -> Result<(), Failure>;
}

pub fn all() -> Vec<Box<dyn Backend>> {
    vec![Box::new(Desktop::new()), Box::new(Device::new())]
}

pub fn of(target: &Target) -> Result<Box<dyn Backend>, Failure> {
    let found = all().into_iter().find(|backend| backend.has(target));
    found.ok_or_else(|| {
        let message = format!("nothing here operates '{}'", target.id);
        Failure::new(Code::ChooseTarget, message).next("aui targets")
    })
}
