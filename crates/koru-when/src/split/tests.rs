// SPDX-License-Identifier: MPL-2.0

use super::*;
use chrono::{NaiveDate, NaiveDateTime};

/// Monday 31 August 2026, a quarter past ten.
fn here() -> Reference {
    Reference::without_selection(wall(2026, 8, 31, 10, 15))
}

fn day(year: i32, month: u32, day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(year, month, day).unwrap()
}

fn wall(year: i32, month: u32, on: u32, hour: u32, minute: u32) -> NaiveDateTime {
    day(year, month, on).and_hms_opt(hour, minute, 0).unwrap()
}

fn split(input: &str, order: DateOrder, language: Language) -> Option<(String, When)> {
    split_due_phrase(input, here(), order, language).map(|split| (split.title, split.due))
}

fn english(input: &str) -> Option<(String, When)> {
    split(input, DateOrder::MonthFirst, Language::English)
}

fn named(title: &str, due: When) -> Option<(String, When)> {
    Some((title.to_owned(), due))
}

/// Each language's own word for tomorrow, set off by a space.
#[test]
fn every_language_reads_its_own_words() {
    let tomorrow = When::Date(day(2026, 9, 1));
    for (language, line, title) in [
        (Language::English, "Buy oat milk tomorrow", "Buy oat milk"),
        (Language::Spanish, "Comprar leche mañana", "Comprar leche"),
        (
            Language::PortugueseBrazil,
            "Comprar leite amanhã",
            "Comprar leite",
        ),
        (Language::German, "Milch kaufen morgen", "Milch kaufen"),
        (
            Language::French,
            "Acheter du lait demain",
            "Acheter du lait",
        ),
        (Language::Arabic, "شراء الحليب غدًا", "شراء الحليب"),
        (Language::ChineseSimplified, "买牛奶 明天", "买牛奶"),
        (Language::Japanese, "牛乳を買う 明日", "牛乳を買う"),
    ] {
        assert_eq!(
            split(line, DateOrder::DayFirst, language),
            named(title, tomorrow),
            "{}",
            language.tag()
        );
    }
}

/// What is the same in every language: English shorthand, numbers, ISO dates.
#[test]
fn english_and_numbers_work_in_every_language_and_order() {
    for language in Language::ALL {
        for order in [
            DateOrder::MonthFirst,
            DateOrder::DayFirst,
            DateOrder::YearFirst,
        ] {
            for (phrase, due) in [
                ("tomorrow", day(2026, 9, 1)),
                ("+3d", day(2026, 9, 3)),
                ("2w", day(2026, 9, 14)),
                ("2026-12-20", day(2026, 12, 20)),
            ] {
                assert_eq!(
                    split(&format!("X {phrase}"), order, language),
                    named("X", When::Date(due)),
                    "{} {order:?} {phrase}",
                    language.tag()
                );
            }
        }
    }
}

#[test]
fn a_slash_date_follows_the_locales_order() {
    for (order, due) in [
        (DateOrder::MonthFirst, Some(day(2026, 10, 11))),
        (DateOrder::DayFirst, Some(day(2026, 11, 10))),
        (DateOrder::YearFirst, None),
    ] {
        assert_eq!(
            split("Pay rent 10/11", order, Language::English).map(|(_, due)| due),
            due.map(When::Date),
            "{order:?}"
        );
    }
}

/// The whole phrase goes, not the part of it that also reads as a date.
#[test]
fn the_longest_phrase_wins() {
    for (phrase, due) in [
        ("in 3 days", When::Date(day(2026, 9, 3))),
        ("next tuesday", When::Date(day(2026, 9, 8))),
        ("next tuesday at 9am", When::Wall(wall(2026, 9, 8, 9, 0))),
        ("aug 31 2027 at 9 pm", When::Wall(wall(2027, 8, 31, 21, 0))),
    ] {
        assert_eq!(english(&format!("Ship it {phrase}")), named("Ship it", due));
    }
}

#[test]
fn the_at_in_front_of_a_time_goes_with_it() {
    let five = When::Wall(wall(2026, 8, 31, 17, 0));
    assert_eq!(english("Call Ana at 5pm"), named("Call Ana", five));
    assert_eq!(english("Call Ana At 5 pm"), named("Call Ana", five));
    // In front of a day it is the title's own, and alone it is all of it.
    assert_eq!(
        english("Look at tomorrow"),
        named("Look at", When::Date(day(2026, 9, 1)))
    );
    assert_eq!(english("At 5pm"), named("At", five));
    for (phrase, hour) in [("a las 17:00", 17), ("a la 13:00", 13)] {
        assert_eq!(
            split(
                &format!("Llamar a Ana {phrase}"),
                DateOrder::DayFirst,
                Language::Spanish
            ),
            named("Llamar a Ana", When::Wall(wall(2026, 8, 31, hour, 0)))
        );
    }
}

/// A number is not a date, a date in the middle is part of the sentence, and a
/// date alone is a title.
#[test]
fn what_only_looks_like_a_date_stays_in_the_title() {
    for language in Language::ALL {
        for line in [
            "Fix issue 42",
            "Read chapter 2026",
            "Ship version 1.2",
            "Plan tomorrow's party",
            "Book tomorrow for Ana",
            "tomorrow",
            "2026-12-20",
            "",
            "   ",
        ] {
            assert_eq!(
                split(line, DateOrder::MonthFirst, language),
                None,
                "{} {line:?}",
                language.tag()
            );
        }
    }
}

#[test]
fn the_rest_of_the_title_keeps_its_words() {
    assert_eq!(
        english("  Ship the beta soonish   tuesday "),
        named("Ship the beta soonish", When::Date(day(2026, 9, 1)))
    );
}

/// A language's own word between a day and a time, so a longer phrase is never
/// read as only the time at its end.
#[test]
fn a_day_and_a_time_are_read_together_in_every_language() {
    let due = When::Wall(wall(2026, 9, 1, 9, 0));
    for (language, phrase) in [
        (Language::English, "tomorrow at 9:00"),
        (Language::Spanish, "mañana a las 9:00"),
        (Language::PortugueseBrazil, "amanhã às 9:00"),
        (Language::German, "morgen um 9:00"),
        (Language::French, "demain à 9:00"),
        (Language::Arabic, "غدًا الساعة 9:00"),
        (Language::ChineseSimplified, "明天 9:00"),
        (Language::Japanese, "明日 9:00"),
    ] {
        assert_eq!(
            split(&format!("X {phrase}"), DateOrder::DayFirst, language),
            named("X", due),
            "{}",
            language.tag()
        );
    }
}
