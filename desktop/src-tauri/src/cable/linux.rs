//! The virtual microphone as the rest of the program sees it. On Linux it is
//! Frequency's own, already has the right name, and `sound` makes it.

use crate::sound;
use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CableMic {
    /// As other programs show it.
    pub name: String,
    pub renamed: bool,
}

pub fn microphone() -> Option<CableMic> {
    Some(CableMic { name: sound::microphone()?.into(), renamed: true })
}
