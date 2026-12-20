// SPDX-License-Identifier: MPL-2.0

//! A typed line, split into what to do and when: `Buy oat milk tomorrow`.
//!
//! Only the **end** of the line is read. A date in the middle of a sentence is
//! part of the sentence, and taking it out would leave a title nobody typed.

use crate::{DateOrder, Language, Reference, Vocabulary, When, parse_in};

/// The most trailing words read as a date: `aug 31 2027 at 9 pm`.
///
/// More words cannot take more of a title than the person meant: a phrase
/// counts only when the grammar reads all of it. Fewer would read the end of a
/// longer date as a whole one, and `next tuesday at 9am` as *tuesday at 9am*.
const MAX_WORDS: usize = 6;

/// What is left of the line, and the date at its end.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SplitDue {
    pub title: String,
    pub due: When,
}

/// Split a trailing date off `input`. `None` when it does not end in one.
///
/// The **longest** phrase that parses wins, in the app's language first and in
/// English otherwise: English shorthand (`fri`, `+3d`) is typed in every
/// language. An ISO date reads as one whatever order the locale writes dates
/// in.
///
/// A phrase that would leave no title is refused. Somebody typing only
/// `tomorrow` means a task called *tomorrow*.
pub fn split_due_phrase(
    input: &str,
    at: Reference,
    order: DateOrder,
    language: Language,
) -> Option<SplitDue> {
    let words: Vec<&str> = input.split_whitespace().collect();
    let longest = MAX_WORDS.min(words.len().saturating_sub(1));
    (1..=longest).rev().find_map(|take| {
        let (title, phrase) = words.split_at(words.len() - take);
        let phrase = phrase.join(" ");
        readings(order, language).find_map(|(order, words)| {
            let due = parse_in(&phrase, at, order, words)?;
            let title = without_at(title, due, words).join(" ");
            Some(SplitDue { title, due })
        })
    })
}

/// The ways one phrase is read, in order of preference.
fn readings(
    order: DateOrder,
    language: Language,
) -> impl Iterator<Item = (DateOrder, &'static Vocabulary)> {
    let local = language.vocabulary();
    let english = Language::English.vocabulary();
    [
        Some((order, local)),
        (language != Language::English).then_some((order, english)),
        // The only one of the three orders that reads `2026-12-20`. It reads
        // nothing the locale's own order reads differently.
        (order != DateOrder::YearFirst).then_some((DateOrder::YearFirst, english)),
    ]
    .into_iter()
    .flatten()
}

/// The `at` of `Call Ana at 5pm` goes with the time. Between a day and a time
/// the grammar reads it itself, so this is only the one in front of both.
fn without_at<'a, 'b>(title: &'a [&'b str], due: When, words: &Vocabulary) -> &'a [&'b str] {
    if !matches!(due, When::Wall(_)) {
        return title;
    }
    // Two words first: Spanish says `a las`.
    [2, 1]
        .into_iter()
        .filter(|take| title.len() > *take)
        .map(|take| title.split_at(title.len() - take))
        .find(|(_, at)| Vocabulary::is(words.at_word, &at.concat().to_lowercase()))
        .map_or(title, |(rest, _)| rest)
}

#[cfg(test)]
mod tests;
