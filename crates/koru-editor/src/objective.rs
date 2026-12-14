// SPDX-License-Identifier: MPL-2.0

//! Bounded, plain-text context for a Bot assignment.

use koru_core::NodeId;
use koru_core::schema::WorkspaceDoc;

/// Maximum number of characters to quote from a row.
pub const OBJECTIVE_CHARS: usize = 8_192;

/// The plain words of one row, trimmed and bounded.
///
/// The runs are joined and nothing else is kept — marks, pills and attributes
/// are how the row is *drawn*, not what the person asked for. A row that
/// cannot be read at all answers with nothing, which opens an empty box rather
/// than refusing the gesture.
pub fn row_words(ws: &WorkspaceDoc, node: NodeId) -> String {
    let Ok(runs) = ws.runs(node) else {
        return String::new();
    };
    let mut words = String::new();
    for run in &runs {
        words.push_str(&run.text);
    }
    let words = words.trim();
    match words.chars().count() > OBJECTIVE_CHARS {
        true => words.chars().take(OBJECTIVE_CHARS).collect(),
        false => words.to_owned(),
    }
}

#[cfg(test)]
mod tests;
