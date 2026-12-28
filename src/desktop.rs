use std::ffi::OsStr;

use crate::protocol::Destination;

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub use macos::*;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::*;

pub const NAME: &str = "HF Access Desk";

impl Destination {
    pub fn parse(argument: &OsStr) -> Option<Self> {
        match argument.to_str()? {
            "hf-access-desk:pending" => Some(Self::Pending),
            "hf-access-desk:settings" => Some(Self::Settings),
            _ => None,
        }
    }

    fn uri(self) -> &'static str {
        match self {
            Self::Pending => "hf-access-desk:pending",
            Self::Settings => "hf-access-desk:settings",
        }
    }
}
