//! What an attempt needs from an agent (PLAN section 7): start, and go on.
//! Below it grows Conyard's own agent (docs/HARNESS.md). Nothing uses it yet.

pub mod claude;
pub mod desk;
pub mod edit;
pub mod outline;
pub mod own;
pub mod place;
pub mod read;
pub mod search;
pub mod talk;

use crate::runner::{Progress, Stop};

/// An agent that can begin a task and carry on in the same session.
pub trait Agent {
    fn start(&self, prompt: &str, progress: &mut Progress) -> Result<Stop, String>;
    fn resume(&self, prompt: &str, progress: &mut Progress) -> Result<Stop, String>;
}
