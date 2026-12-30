//! What an attempt needs from an agent (PLAN section 7): start, and go on.

use crate::runner::{Progress, Stop};

/// An agent that can begin a task and carry on in the same session.
pub trait Agent {
    fn start(&self, prompt: &str, progress: &mut Progress) -> Result<Stop, String>;
    fn resume(&self, prompt: &str, progress: &mut Progress) -> Result<Stop, String>;
}
