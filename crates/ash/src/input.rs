use ard::feeder::{self, Offer, State};

use crate::chosen::asks_for_input;
use crate::cmdline::Script;

pub const WITHOUT: &str = "to run it without any, add: < /dev/null";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Input {
    Given,
    Nothing,
    Silent,
    LeftOut,
    Unclear,
}

impl Input {
    pub fn of_call(script: Option<&Script>, can_take: bool) -> Self {
        let asks = script.is_some_and(asks_for_input);
        match feeder::offer() {
            Offer::Given => Self::Given,
            Offer::Around if asks => Self::Given,
            Offer::Maybe if asks || can_take => Self::Given,
            Offer::Above | Offer::Commands if asks => Self::Unclear,
            Offer::Silent => Self::Silent,
            Offer::Commands | Offer::Nothing => Self::Nothing,
            Offer::Maybe | Offer::Around | Offer::Above => match feeder::state() {
                State::Waiting => Self::LeftOut,
                State::Silent | State::Ended => Self::Nothing,
            },
        }
    }

    pub fn is_given(self) -> bool {
        self == Self::Given
    }

    pub fn came_late(self) -> bool {
        self == Self::Silent && feeder::state() == State::Waiting
    }
}

pub fn is_empty() -> bool {
    feeder::is_empty()
}

pub fn can_be_script() -> bool {
    matches!(feeder::offer(), Offer::Given | Offer::Maybe | Offer::Around) && !is_empty()
}

pub fn is_left_over() -> bool {
    feeder::offer() == Offer::Given && !is_empty()
}
