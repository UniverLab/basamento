//! The agent skill that `basamento skill` prints: when to search, how to ask, how to cite.

use basamento::output::out;
use basamento_core::Result;

/// The skill text. It lives in `skill.md`, beside this file, so it reads as Markdown.
pub const SKILL: &str = include_str!("skill.md");

/// Writes the skill to standard output, as it is.
pub fn print() -> Result<()> {
    out(SKILL)
}
