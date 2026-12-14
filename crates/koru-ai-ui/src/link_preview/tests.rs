// SPDX-License-Identifier: MPL-2.0

//! Link previews (2026-11-27).

use super::*;

fn page(url: &str) -> reqwest::Url {
    reqwest::Url::parse(url).unwrap()
}

/// **A page's head says what it is**: Open Graph first, then the plain
/// title and description; relative addresses read against the page; its
/// references decoded; a script's insides are not tags.
#[test]
fn a_head_gives_its_title_description_picture_and_icon() {
    let html = r#"<!doctype html><html><head>
        <meta charset="utf-8">
        <title>Plain &amp; simple</title>
        <script>var x = "<meta property='og:title' content='Wrong'>";</script>
        <meta property="og:title" content="Koru &#8211; notes that stay yours">
        <meta name="description" content="Local-first   notes.">
        <meta property="og:image" content="/img/card.png">
        <link rel="icon" type="image/svg+xml" href="/icon.svg">
        <link rel="shortcut icon" href="favicon-32.png">
        </head><body><meta property="og:title" content="Body"></body></html>"#;
    let preview = read_head(html, &page("https://www.koru.do/docs/start"));
    assert_eq!(
        preview.title.as_deref(),
        Some("Koru – notes that stay yours")
    );
    assert_eq!(preview.description.as_deref(), Some("Local-first notes."));
    assert_eq!(preview.site, "koru.do");
    assert_eq!(
        preview.image.as_deref(),
        Some("https://www.koru.do/img/card.png")
    );
    assert_eq!(
        preview.icon.as_deref(),
        Some("https://www.koru.do/docs/favicon-32.png"),
        "the SVG icon cannot be drawn; the next one is"
    );

    // No Open Graph: the title, and the site's favicon.
    let preview = read_head(
        "<HEAD><TITLE>\n  A   plain page\n</TITLE></HEAD>",
        &page("http://example.org/a/b"),
    );
    assert_eq!(preview.title.as_deref(), Some("A plain page"));
    assert_eq!(preview.description, None);
    assert_eq!(
        preview.icon.as_deref(),
        Some("http://example.org/favicon.ico")
    );
}

/// **Never this computer or its network**: localhost, private, loopback
/// and link-local addresses, and names only a local network knows.
#[test]
fn private_and_local_addresses_are_never_asked() {
    for url in [
        "http://localhost:3000/",
        "http://127.0.0.1/",
        "http://10.0.0.8/admin",
        "http://192.168.1.1/",
        "http://172.20.0.1/",
        "http://169.254.169.254/latest/meta-data",
        "http://100.64.0.1/",
        "http://[::1]/",
        "http://[fd00::1]/",
        "http://[::ffff:192.168.0.1]/",
        "http://printer.local/",
        "http://intranet/",
        "file:///C:/Users/example/a.txt",
    ] {
        assert!(!allowed(&page(url)), "{url}");
    }
    for url in [
        "https://koru.do/",
        "https://8.8.8.8/",
        "http://[2606:4700::1111]/",
    ] {
        assert!(allowed(&page(url)), "{url}");
    }
}

fn titles<'a>(known: &'a [(&'a str, &'a str)]) -> impl FnMut(&str) -> Lookup + 'a {
    move |url| {
        known
            .iter()
            .find(|(address, _)| *address == url)
            .map_or(Lookup::Skipped, |(_, title)| {
                Lookup::Ready(Preview {
                    title: Some((*title).to_owned()),
                    site: "site".into(),
                    icon: Some("https://site.test/icon.png".into()),
                    ..Preview::default()
                })
            })
    }
}

/// **A bare address reads as its page's title; written words stay**,
/// each with its icon's room until a fetch fails. Code, pictures and
/// skipped addresses are left as written.
#[test]
fn bare_addresses_take_their_title_and_written_links_keep_their_words() {
    let known = [
        ("https://koru.do", "Koru *notes*"),
        ("https://docs.koru.do/guide", "Guide"),
    ];
    let mut lookup = titles(&known);
    let source = "See https://koru.do, or [the guide](https://docs.koru.do/guide).\n\
                  `https://koru.do` stays code, as does\n\
                  ```\nhttps://koru.do\n```\n\
                  ![logo](https://koru.do) and https://unknown.test stay.\n";
    let projected = project(source, &mut lookup);
    assert_eq!(
        projected,
        format!(
            "See [{LEAD}Koru \\*notes\\*](https://koru.do), or [{LEAD}the guide](https://docs.koru.do/guide).\n\
             `https://koru.do` stays code, as does\n\
             ```\nhttps://koru.do\n```\n\
             ![logo](https://koru.do) and https://unknown.test stay.\n"
        )
    );
    // `<…>` reads as its title too.
    let projected = project("Open <https://koru.do> now", &mut lookup);
    assert_eq!(
        projected,
        format!("Open [{LEAD}Koru \\*notes\\*](https://koru.do) now")
    );
    // Pending links reserve space. Failed links keep their original text.
    let mut pending = |_: &str| Lookup::Pending;
    assert_eq!(
        project(
            "See [Guide](https://pending.test) and https://pending.test",
            &mut pending
        ),
        format!(
            "See [{LEAD}Guide](https://pending.test) and [{LEAD}https://pending.test](https://pending.test)"
        )
    );
    let mut failed = |_: &str| Lookup::Failed;
    let source = "See [Guide](https://failed.test), <https://failed.test> or https://failed.test";
    assert_eq!(project(source, &mut failed), source);
    // Nothing fetched, nothing changed — and no copy made.
    let mut skipped = |_: &str| Lookup::Skipped;
    assert!(matches!(
        project("Plain https://a.test text", &mut skipped),
        Cow::Borrowed(_)
    ));
}

/// **What a chat asks the cache**: a page put there is there, and each
/// answer moves the generation on so chats lay their replies out again.
#[test]
fn the_cache_answers_and_counts_its_answers() {
    let url = "https://cache.test/one";
    assert_eq!(lookup(url), None, "under test nothing is fetched");
    let before = generation();
    insert_for_test(
        url,
        Preview {
            title: Some("One".into()),
            site: "cache.test".into(),
            ..Preview::default()
        },
    );
    assert!(generation() > before);
    assert_eq!(lookup(url).and_then(|p| p.title).as_deref(), Some("One"));
}

/// **A real page, over the network** — run by hand
/// (`cargo test -p koru-ai-ui --lib real_page -- --ignored`), never in CI.
#[test]
#[ignore = "reads a page on the web"]
fn a_real_page_is_read() {
    let preview = fetch("https://www.rust-lang.org/").expect("read");
    eprintln!("{preview:#?}");
    assert!(preview.title.is_some());
    assert!(preview.icon.is_some());
}
