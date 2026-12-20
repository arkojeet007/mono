// SPDX-License-Identifier: MPL-2.0

use super::*;

fn everything() -> Sections {
    Sections::koru()
}

fn found(lang: Lang, query: &str) -> Vec<&'static str> {
    find_pages(everything(), true, lang, query)
        .into_iter()
        .map(FoundPage::token)
        .collect()
}

/// Every page is found by its own name, in all eight languages.
#[test]
fn every_page_is_found_by_its_name_in_every_language() {
    for lang in Lang::ALL {
        for page in FoundPage::all(everything(), true) {
            let name = page.label(lang);
            assert!(!name.is_empty(), "{page:?} has no name in {}", lang.tag());
            assert!(
                find_pages(everything(), true, lang, name).contains(&page),
                "{page:?} is not found by {name} in {}",
                lang.tag()
            );
        }
    }
}

#[test]
fn a_page_is_found_by_a_setting_on_it() {
    assert!(found(Lang::En, "dark").contains(&"appearance"));
    assert!(found(Lang::En, "microphone").contains(&"voice"));
    assert!(found(Lang::En, "pair").contains(&"devices"));
    assert!(found(Lang::En, "archive").contains(&"workspaces"));
    // English words work whatever the language.
    assert!(found(Lang::De, "subscription").contains(&"cloud"));
    assert!(found(Lang::De, "koppeln").contains(&"devices"));
}

/// Words that are no setting of Koru's lead nowhere.
#[test]
fn nothing_typed_and_words_about_nothing_find_nothing() {
    assert!(found(Lang::En, "").is_empty());
    assert!(found(Lang::En, "   ").is_empty());
    assert!(found(Lang::En, "relay").is_empty());
    assert!(found(Lang::En, "zebra crossing").is_empty());
}

#[test]
fn the_page_that_is_named_comes_first() {
    assert_eq!(found(Lang::En, "voice").first(), Some(&"voice"));
    assert_eq!(found(Lang::En, "work").first(), Some(&"workspaces"));
}

/// What was remembered under a token is found again by it.
#[test]
fn a_token_names_one_page_and_comes_back_as_it() {
    let mut seen = std::collections::HashSet::new();
    for page in FoundPage::all(everything(), true) {
        assert!(seen.insert(page.token()), "{} twice", page.token());
        assert_eq!(FoundPage::from_token(page.token()), Some(page));
    }
    assert_eq!(FoundPage::from_token("nowhere"), None);
}

#[test]
fn a_build_without_koru_cloud_finds_no_page_about_it() {
    let pages = find_pages(everything(), false, Lang::En, "cloud");
    assert!(!pages.contains(&FoundPage::Account(AccountPage::Cloud)));
}
