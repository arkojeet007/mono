// SPDX-License-Identifier: MPL-2.0

use std::time::{Duration, Instant};

use koru_ai_core::{
    AiProviderId, Chat, ChatId, ChatRole, Message, MessageId, MessageState, ModelSelection,
    ReasoningChoice, Timestamp,
};
use koru_ai_wire::ChatTranscript;
use koru_draw::geometry::Rect;
use vello::Scene;
use vello::kurbo::Affine;
use winit::event::MouseScrollDelta;
use winit::keyboard::{Key as WinitKey, ModifiersState, NamedKey};
use winit::window::CursorIcon;

use super::*;
use crate::ChatSurface;

const DOCUMENT: &str = "koru://doc/0b9c1f1e-6a0e-4b7a-9f53-2d8f0c6a7e11";

#[test]
fn bot_references_are_clickable_without_a_url_card_and_web_cards_still_work() {
    let bot = uuid::Uuid::new_v4();
    let url = koru_link::bot_link(bot, "Scout");
    let mut surface = surface_with(&format!("[Scout]({url}) and [website](https://k.test/)"));
    let point = point_on(&surface, "https://k.test/");
    surface.mouse_move(point.0, point.1);
    assert!(
        surface
            .link_card
            .visible(Instant::now() + Duration::from_secs(1))
    );
    let point = point_on(&surface, &url);
    surface.mouse_move(point.0, point.1);
    assert!(
        !surface
            .link_card
            .visible(Instant::now() + Duration::from_secs(1))
    );
    assert!(surface.link_card.deadline().is_none());
    assert!(surface.mouse_down(point.0, point.1));
    surface.mouse_up();
    assert!(
        matches!(surface.take_open_document_request(), Some(koru_link::KoruLink::Bot { bot: actual, .. }) if actual == bot)
    );
}

/// A reply with a link in every kind of block a reply has: a paragraph, a
/// list item, a quote, a heading, bold and italic, an autolink, an address
/// written bare, and a table whose cells hold a web link and a document.
fn every_kind_of_link() -> String {
    format!(
        "Intro [para](https://k.test/p) text\n\n\
         - an item [list](https://k.test/l)\n\n\
         > quoted [quote](https://k.test/q)\n\n\
         ## Heading [head](https://k.test/h)\n\n\
         **bold [bold](https://k.test/b)** and *[italic](https://k.test/i)*\n\n\
         <https://k.test/auto>\n\n\
         Bare https://k.test/bare here.\n\n\
         | Video | Where |\n\
         | --- | --- |\n\
         | Intro | [Walkthrough](https://youtu.test/1) |\n\
         | Plan | [The plan]({DOCUMENT}) |\n\
         | Raw | https://k.test/cell |\n"
    )
}

/// A finished reply holding `markdown`, laid out in a window tall enough
/// that none of it scrolls.
fn surface_with(markdown: &str) -> ChatSurface {
    let now = Timestamp::from_millis(1);
    let chat_id = ChatId::new();
    let reply = MessageId::new();
    let mut surface = ChatSurface::new();
    surface.lang = koru_i18n::Lang::En;
    surface.set_viewport(Rect::new(0.0, 0.0, 1000.0, 3000.0));
    surface.transcript = Some(ChatTranscript {
        active_attempt: None,
        sources: Vec::new(),
        chat: Chat {
            id: chat_id,
            title: "Videos".into(),
            private: false,
            current_model: ModelSelection {
                provider: AiProviderId::parse(AiProviderId::OPENAI).unwrap(),
                requested_model: "gpt-test".into(),
                default_reasoning: ReasoningChoice::Default,
            },
            branched_from: None,
            agent_working_folder: None,
            agent_mode: None,
            agent_fast: None,
            pinned_at: None,
            profile_id: None,
            bot: None,
            created_at: now,
            updated_at: now,
        },
        tool_policy: koru_ai_core::ChatToolPolicy {
            chat_id,
            mode: koru_ai_core::ToolMode::Manual,
            workspace_ids: Vec::new(),
        },
        tool_activities: Vec::new(),
        notices: Vec::new(),
        blocks: koru_ai_core::finalize_markdown(reply, markdown),
        messages: vec![Message {
            id: reply,
            chat_id,
            ordinal: 0,
            role: ChatRole::Assistant,
            state: MessageState::Complete,
            markdown: markdown.to_owned(),
            origin_message_id: None,
            provider: None,
            requested_model: None,
            resolved_model: None,
            error_class: None,
            created_at: now,
            completed_at: Some(now),
        }],
        pinned_documents: Vec::new(),
        feedback: Vec::new(),
        usage: Vec::new(),
        reasoning_control: None,
        agent_commands: None,
        attachments: Vec::new(),
    });
    surface.validated_ready = true;
    let width = surface.conversation_rect().w;
    surface.rebuild_messages(width);
    surface
}

/// A point in the window on a link to `url`, found by sweeping each block
/// of the reply the way the surface asks it.
fn point_on(surface: &ChatSurface, url: &str) -> (f32, f32) {
    let message = &surface.message_layouts[0];
    for (index, block) in message.blocks.iter().enumerate() {
        let (_, (ox, oy)) = surface.response_layout(0, Some(index)).unwrap();
        let mut y = 1.0;
        while y < block.height() {
            let mut x = 1.0;
            while x < block.width() {
                if block.link_at(x, y).is_some_and(|link| link.url == url) {
                    // The middle of the link's height at this x, not its top
                    // edge: a block below a heading starts at a fractional y,
                    // and an edge point can round into the row above.
                    let mut bottom = y;
                    while block
                        .link_at(x, bottom + 1.0)
                        .is_some_and(|link| link.url == url)
                    {
                        bottom += 1.0;
                    }
                    return (ox + x, oy + (y + bottom) * 0.5);
                }
                x += 2.0;
            }
            y += 2.0;
        }
    }
    panic!("no block draws a link to {url}")
}

fn opened() -> Vec<String> {
    crate::tests::OPENED.with(|opened| opened.borrow().clone())
}

fn copied() -> Vec<String> {
    crate::tests::COPIED.with(|copied| copied.borrow().clone())
}

/// Rest on the link at `point` past the wait, and draw so the card has its
/// place.
fn show_card(surface: &mut ChatSurface, point: (f32, f32)) -> Rect {
    surface.mouse_move(point.0, point.1);
    assert!(
        surface.link_card_buttons().is_empty(),
        "no card before the wait"
    );
    let due = surface.link_card.deadline().expect("the wait is scheduled");
    assert!(
        due <= Instant::now() + theme::motion::tooltip().hover_delay + Duration::from_millis(5)
    );
    surface.link_card.rest(Duration::from_secs(1));
    assert!(
        surface.link_card.maintain(Instant::now()),
        "a frame to show it"
    );
    assert!(!surface.link_card.maintain(Instant::now()), "and only one");
    surface.draw(&mut Scene::new(), Affine::IDENTITY);
    surface
        .link_card
        .card_rect(Instant::now())
        .expect("the card is up")
}

fn middle(rect: Rect) -> (f32, f32) {
    (rect.x + rect.w * 0.5, rect.y + rect.h * 0.5)
}

/// **Every link in a reply has a hit region** (D95): in a paragraph, a
/// list item, a quote, a heading, bold and italic, an autolink, a bare
/// address, and a table's cell — each found, pressed and pointed at as a
/// link, with the arrow (ADR-215).
#[test]
fn a_link_in_every_kind_of_block_is_a_link() {
    let mut surface = surface_with(&every_kind_of_link());
    for url in [
        "https://k.test/p",
        "https://k.test/l",
        "https://k.test/q",
        "https://k.test/h",
        "https://k.test/b",
        "https://k.test/i",
        "https://k.test/auto",
        "https://k.test/bare",
        "https://youtu.test/1",
        DOCUMENT,
        "https://k.test/cell",
    ] {
        let (x, y) = point_on(&surface, url);
        assert_eq!(
            surface.conversation_link_at(x, y).map(|link| link.url),
            Some(url.to_owned()),
            "{url}"
        );
        assert_eq!(
            surface.response_text_hit(x, y).and_then(|hit| hit.link),
            Some(url.to_owned()),
            "{url}"
        );
        surface.pointer = (x, y);
        assert_eq!(surface.cursor_icon(), CursorIcon::Default, "{url}");
    }
}

/// **A click on a link in a table's cell opens it** (D95): a web link goes
/// to the browser, a document to the host — what a link in a sentence does.
#[test]
fn clicking_a_link_in_a_table_cell_opens_it() {
    let mut surface = surface_with(&every_kind_of_link());
    let (x, y) = point_on(&surface, "https://youtu.test/1");
    assert!(surface.mouse_down(x, y));
    surface.mouse_up();
    assert_eq!(opened(), vec!["https://youtu.test/1".to_owned()]);

    let (x, y) = point_on(&surface, DOCUMENT);
    assert!(surface.mouse_down(x, y));
    surface.mouse_up();
    assert!(matches!(
        surface.take_open_document_request(),
        Some(koru_link::KoruLink::Document { .. })
    ));
    assert_eq!(opened().len(), 1, "a document is not the browser's");
}

/// A press that slides from one cell's link to another's opens neither.
#[test]
fn a_press_let_go_over_another_link_opens_nothing() {
    let mut surface = surface_with(&every_kind_of_link());
    let (x, y) = point_on(&surface, "https://youtu.test/1");
    let (x2, y2) = point_on(&surface, "https://k.test/cell");
    assert!(surface.mouse_down(x, y));
    surface.mouse_move(x2, y2);
    surface.mouse_up();
    assert!(opened().is_empty());
}

/// **A reply's link shows the document's card** (D95), under the link,
/// with copy and *open* — no pencil, a reply cannot be edited. The card
/// says the address, not `[Walkthrough](…)`. Open does what the click does;
/// copy copies the address.
#[test]
fn a_reply_link_shows_the_card_with_copy_and_open() {
    let mut surface = surface_with(&every_kind_of_link());
    let point = point_on(&surface, "https://youtu.test/1");
    let link = surface.conversation_link_at(point.0, point.1).unwrap();
    assert_eq!(link.url, "https://youtu.test/1");
    let card = show_card(&mut surface, point);
    assert!(
        card.y >= link.anchor.y + link.anchor.h - 4.0 - 0.01,
        "below the link"
    );

    let buttons = surface.link_card_buttons();
    let names = buttons.iter().map(|(_, name)| *name).collect::<Vec<_>>();
    assert_eq!(names, vec!["Copy link", "Open link"]);

    // The pointer crosses onto the card and the card stays.
    let (open, _) = buttons[1];
    let (ox, oy) = middle(open);
    surface.mouse_move(ox, oy);
    assert_eq!(surface.cursor_icon(), CursorIcon::Default);
    assert_eq!(surface.link_card_buttons().len(), 2);
    assert!(surface.mouse_down(ox, oy));
    surface.mouse_up();
    assert_eq!(opened(), vec!["https://youtu.test/1".to_owned()]);
    assert!(surface.link_card_buttons().is_empty(), "the card goes");

    let card = show_card(&mut surface, point);
    let (copy, _) = surface.link_card_buttons()[0];
    assert!(card.contains(middle(copy).0, middle(copy).1));
    let (cx, cy) = middle(copy);
    surface.mouse_move(cx, cy);
    assert!(surface.mouse_down(cx, cy));
    surface.mouse_up();
    assert_eq!(copied(), vec!["https://youtu.test/1".to_owned()]);
    assert_eq!(surface.copy_feedback.label(), Some("Link copied"));
    assert_eq!(opened().len(), 1, "copy opens nothing");
}

/// A bare address's card says the address alone.
#[test]
fn a_bare_address_card_says_only_the_address() {
    let mut surface = surface_with(&every_kind_of_link());
    let (x, y) = point_on(&surface, "https://k.test/bare");
    let link = surface.conversation_link_at(x, y).unwrap();
    assert_eq!(link.url, "https://k.test/bare");
}

/// The card goes when the pointer leaves the link, on Escape (which it
/// spends), and on a scroll.
#[test]
fn leaving_escape_and_a_scroll_let_the_card_go() {
    let mut surface = surface_with(&every_kind_of_link());
    let point = point_on(&surface, "https://k.test/p");
    let card = show_card(&mut surface, point);
    surface.mouse_move(card.x + card.w + 200.0, card.y + card.h + 200.0);
    assert!(surface.link_card_buttons().is_empty());

    show_card(&mut surface, point);
    assert!(surface.key(
        &WinitKey::Named(NamedKey::Escape),
        None,
        ModifiersState::empty()
    ));
    assert!(surface.link_card_buttons().is_empty());

    show_card(&mut surface, point);
    surface.scroll_by(MouseScrollDelta::LineDelta(0.0, -1.0));
    assert!(surface.link_card_buttons().is_empty());
}

#[test]
fn bot_screenshot_links_open_in_the_viewer_from_the_label_and_the_card() {
    use koru_ui::media_viewer::ViewerImage;

    let (mut surface, _commands, _updates) = crate::managed_surface::tests::surface();
    surface.set_viewport(Rect::new(0.0, 0.0, 900.0, 700.0));
    let desktop = "D:/project/node_modules/.cache/review/home-desktop.png";
    let mobile = "D:/project/node_modules/.cache/review/home-mobile.png";
    let mut reply = crate::managed::tests::message(10, uuid::Uuid::new_v4());
    reply.content.body = format!("[Desktop screenshot]({desktop}) · [Mobile screenshot]({mobile})");
    let state = surface.managed.as_mut().unwrap();
    state.messages.clear();
    state.ingest(reply);
    surface.transcript = Some(state.transcript());
    surface.draw(&mut Scene::new(), Affine::IDENTITY);

    let (x, y) = point_on(&surface, desktop);
    assert!(surface.mouse_down(x, y));
    surface.mouse_up();
    assert_eq!(surface.attachment_work.viewer_paths, [Some(desktop.into())]);

    let point = point_on(&surface, mobile);
    set_test_existing_dirs(Some(Vec::new()));
    show_card(&mut surface, point);
    let (x, y) = middle(surface.link_card_buttons()[1].0);
    surface.mouse_move(x, y);
    assert!(surface.mouse_down(x, y));
    surface.mouse_up();
    set_test_existing_dirs(None);
    assert_eq!(
        surface.attachment_work.viewer_paths,
        [Some(desktop.into()), Some(mobile.into())]
    );
    assert!(surface.file_link_menu.is_none());
    assert!(opened().is_empty());

    // Complete the second request in memory, as the image worker would.
    let image = ViewerImage::from_rgba(image::RgbaImage::new(10, 20), (10, 20)).unwrap();
    surface
        .attachment_work
        .inject(crate::attachments::Event::ViewerReady {
            chat: surface.current_chat_id().unwrap(),
            id: surface.attachment_work.viewer_fetched[1],
            picture: Some((image.into(), bytes::Bytes::from_static(b"png"))),
        });
    assert!(surface.maintain_attachments());
    assert_eq!(
        surface.viewer_semantics(surface.lang).unwrap().name,
        "home-mobile.png"
    );
}

/// **A file's path in a reply is a link** (Steven, 2026-11-25): its card
/// says the path with Copy and Open, a picture opens directly in the chat's
/// viewer, and clicking any other file opens the file-reference menu (*Open
/// file*, *Open in default app*, *Reveal in Explorer/Finder*, *Copy path*).
#[test]
fn a_path_in_a_reply_opens_a_picture_in_the_viewer_and_a_file_in_the_preview() {
    let picture = r"D:\agents\scout\post.png";
    let notes = r"D:\agents\scout\notes.txt";
    let mut surface = surface_with(&format!(
        "The image: `{picture}`\n\nThe notes are at {notes} too."
    ));
    surface.offer_reveal_paths(true);
    let picture_url = surface_url(&surface, picture);
    let (x, y) = point_on(&surface, &picture_url);
    let link = surface.conversation_link_at(x, y).unwrap();
    assert_eq!(
        crate::file_citations::address_for_card(&link.url),
        picture,
        "the card says the path"
    );
    assert!(surface.mouse_down(x, y));
    surface.mouse_up();
    assert_eq!(
        surface.attachment_work.viewer_paths,
        vec![Some(std::path::PathBuf::from(picture))]
    );
    assert!(surface.file_link_menu.is_none());
    assert!(surface.take_attachment_open_request().is_none());

    let notes_url = surface_url(&surface, notes);
    let (x, y) = point_on(&surface, &notes_url);
    assert!(surface.mouse_down(x, y));
    surface.mouse_up();
    let menu = surface
        .file_link_menu
        .as_ref()
        .expect("clicking a non-image file opens its options menu");
    let actions: Vec<_> = menu.menu.items().iter().map(|item| item.action).collect();
    assert_eq!(
        actions,
        vec![
            FileLinkAction::OpenFile,
            FileLinkAction::OpenInDefaultApp,
            FileLinkAction::Reveal,
            FileLinkAction::CopyPath,
        ]
    );
    assert!(surface.take_attachment_open_request().is_none());

    // Choosing Open file asks the host to open the file in Koru.
    assert!(surface.activate_file_link_menu_item(0));
    assert!(surface.file_link_menu.is_none());
    assert_eq!(
        surface
            .take_attachment_open_request()
            .and_then(|request| request.reference_path),
        Some(std::path::PathBuf::from(notes))
    );
    assert!(opened().is_empty(), "a file is not the browser's");
}

#[test]
fn project_relative_file_reference_links_and_offers_open_default_app_reveal_and_copy() {
    let root = if cfg!(windows) {
        std::path::PathBuf::from(r"C:\work\koru-mono")
    } else {
        std::path::PathBuf::from("/work/koru-mono")
    };
    let draft = root
        .join("docs")
        .join("features")
        .join("object-links")
        .join("TECHNICAL.rev1.md");
    let script = root.join("scripts").join("build.bat");
    let folder = root.join("docs");
    crate::file_citations::set_test_existing_paths(Some(vec![
        draft.clone(),
        script.clone(),
        folder.clone(),
    ]));
    set_test_existing_dirs(Some(vec![folder.clone()]));

    let markdown = "The technical draft is ready for your review: `docs/features/object-links/TECHNICAL.rev1.md`. Script: `scripts/build.bat`. Folder: `docs/features/..` and `docs/`.";
    let mut surface = surface_with(markdown);
    surface.offer_reveal_paths(true);
    surface
        .transcript
        .as_mut()
        .unwrap()
        .chat
        .agent_working_folder = Some(root.to_string_lossy().into_owned());
    let width = surface.conversation_rect().w;
    surface.rebuild_messages(width);

    let draft_str = draft.to_string_lossy().into_owned();
    let draft_url = surface_url(&surface, &draft_str);
    let (x, y) = point_on(&surface, &draft_url);

    // 1. Clicking opens the menu and draws cleanly.
    assert!(surface.mouse_down(x, y));
    surface.mouse_up();
    assert!(surface.file_link_menu.is_some());
    surface.draw(&mut Scene::new(), Affine::IDENTITY);

    // 2. Open in default app opens safe markdown via desktop opener.
    let before_desktop =
        crate::tool_output::open_path::OPENED_DESKTOP_PATHS.with(|paths| paths.borrow().len());
    assert!(surface.file_link_menu_key(&WinitKey::Named(NamedKey::ArrowDown)) == Some(true));
    assert!(surface.file_link_menu_key(&WinitKey::Named(NamedKey::Enter)) == Some(true));
    assert!(surface.file_link_menu.is_none());
    crate::tool_output::open_path::OPENED_DESKTOP_PATHS.with(|paths| {
        let paths = paths.borrow();
        assert_eq!(paths.len(), before_desktop + 1);
        assert_eq!(paths.last(), Some(&draft));
    });

    // 3. Reveal in Explorer/Finder queues the host reveal request.
    assert!(surface.mouse_down(x, y));
    surface.mouse_up();
    assert!(surface.activate_file_link_menu_item(2));
    assert_eq!(surface.take_reveal_path_request(), Some(draft.clone()));

    // 4. Copy path puts the resolved path on the clipboard with feedback.
    let before_copied = copied().len();
    assert!(surface.mouse_down(x, y));
    surface.mouse_up();
    assert!(surface.activate_file_link_menu_item(3));
    assert_eq!(copied().len(), before_copied + 1);
    assert_eq!(
        copied().last().map(String::as_str),
        Some(draft_str.as_str())
    );
    assert_eq!(surface.copy_feedback.label(), Some("Path copied"));

    // 5. Open in default app on a script (.bat) safely reveals instead of executing.
    let script_str = script.to_string_lossy().into_owned();
    let script_url = surface_url(&surface, &script_str);
    let (sx, sy) = point_on(&surface, &script_url);
    let before_desktop =
        crate::tool_output::open_path::OPENED_DESKTOP_PATHS.with(|paths| paths.borrow().len());
    assert!(surface.mouse_down(sx, sy));
    surface.mouse_up();
    assert!(surface.activate_file_link_menu_item(1));
    assert_eq!(surface.take_reveal_path_request(), Some(script.clone()));
    crate::tool_output::open_path::OPENED_DESKTOP_PATHS.with(|paths| {
        assert_eq!(
            paths.borrow().len(),
            before_desktop,
            "a script must never be executed by default app"
        );
    });

    // 6. Folder reference offers Open in terminal, Reveal, Copy path (no Open file).
    let folder_str = folder.to_string_lossy().into_owned();
    let folder_url = surface_url(&surface, &folder_str);
    let (fx, fy) = point_on(&surface, &folder_url);
    assert!(surface.mouse_down(fx, fy));
    surface.mouse_up();
    let folder_actions: Vec<_> = surface
        .file_link_menu
        .as_ref()
        .unwrap()
        .menu
        .items()
        .iter()
        .map(|item| item.action)
        .collect();
    assert_eq!(
        folder_actions,
        vec![
            FileLinkAction::OpenInTerminal,
            FileLinkAction::Reveal,
            FileLinkAction::CopyPath,
        ]
    );
    assert!(surface.key(
        &WinitKey::Named(NamedKey::Escape),
        None,
        ModifiersState::empty()
    ));
    assert!(surface.file_link_menu.is_none());

    // 7. When the host does not offer reveal, the Reveal row is hidden.
    surface.offer_reveal_paths(false);
    assert!(surface.mouse_down(x, y));
    surface.mouse_up();
    let actions_without_reveal: Vec<_> = surface
        .file_link_menu
        .as_ref()
        .unwrap()
        .menu
        .items()
        .iter()
        .map(|item| item.action)
        .collect();
    assert_eq!(
        actions_without_reveal,
        vec![
            FileLinkAction::OpenFile,
            FileLinkAction::OpenInDefaultApp,
            FileLinkAction::CopyPath,
        ]
    );

    crate::file_citations::set_test_existing_paths(None);
    set_test_existing_dirs(None);
}

/// The link a reply drew for `path`.
fn surface_url(surface: &ChatSurface, path: &str) -> String {
    surface.message_layouts[0]
        .blocks
        .iter()
        .flat_map(|block| block.links.iter())
        .map(|link| link.url.clone())
        .find(|url| {
            crate::file_citations::path_from_link(url)
                .is_some_and(|p| p == std::path::PathBuf::from(path))
        })
        .unwrap_or_else(|| panic!("no link to {path}"))
}

/// **A web link reads as its page, and its card shows the page** (Steven,
/// 2026-11-27: "show the links in chats similar to what chatgpt and grok
/// do"): a bare address reads as its page's title with room for the site's
/// icon; a link written in words keeps them; resting on it, the card shows
/// the page's preview, which opens the link when pressed. Off, the
/// address reads as written and the card has no preview.
#[test]
fn a_bare_address_reads_as_its_page_and_its_card_shows_the_page() {
    use crate::link_preview::{LEAD, Preview, insert_for_test};
    let url = "https://preview-card.test/start";
    let worded = "https://preview-words.test/guide";
    insert_for_test(
        url,
        Preview {
            title: Some("Koru notes".into()),
            description: Some("Local-first notes that stay yours.".into()),
            site: "preview-card.test".into(),
            image: Some("https://preview-card.test/card.png".into()),
            icon: Some("https://preview-card.test/favicon.ico".into()),
        },
    );
    let markdown = format!("Read {url} first, then [the guide]({worded}).");
    let mut surface = surface_with(&markdown);
    let text = surface.message_layouts[0].blocks[0].text.clone();
    assert!(text.contains(&format!("{LEAD}Koru notes")), "{text:?}");
    assert!(
        !text.contains(url),
        "the address reads as its title: {text:?}"
    );
    assert!(
        text.contains("the guide") && !text.contains(&format!("{LEAD}the guide")),
        "a page that has not answered gets no icon room: {text:?}"
    );

    // Resting on it: the card, with the page under its address.
    let point = point_on(&surface, url);
    let card = show_card(&mut surface, point);
    let panel = surface.link_card.panel_rect().expect("the page's preview");
    assert!(
        card.contains(middle(panel).0, middle(panel).1),
        "part of the card"
    );
    // The pointer crosses onto it and the card stays; a press opens.
    let (px, py) = middle(panel);
    surface.mouse_move(px, py);
    assert_eq!(surface.cursor_icon(), CursorIcon::Default);
    assert!(surface.link_card.card_rect(Instant::now()).is_some());
    let before = opened().len();
    assert!(surface.mouse_down(px, py));
    surface.mouse_up();
    assert_eq!(opened().len(), before + 1);
    assert_eq!(opened().last().map(String::as_str), Some(url));

    // Off: as written, and a card without the page.
    assert!(surface.set_link_previews(false));
    let width = surface.conversation_rect().w;
    surface.rebuild_messages(width);
    let text = surface.message_layouts[0].blocks[0].text.clone();
    assert!(text.contains(url) && !text.contains(LEAD), "{text:?}");
    let point = point_on(&surface, url);
    show_card(&mut surface, point);
    assert_eq!(surface.link_card.panel_rect(), None);
}

/// When the OpenGraph preview sits above the link and the URL pill below it,
/// clicking the link itself between them still opens the link instead of
/// being swallowed by the combined hover rectangle.
#[test]
fn clicking_the_link_between_an_open_og_preview_and_url_bar_opens_it() {
    use crate::link_preview::{Preview, insert_for_test};
    let url = "https://preview-above-link.test/post";
    insert_for_test(
        url,
        Preview {
            title: Some("Post title".into()),
            description: Some("Enough preview text to need room above the link.".into()),
            site: "preview-above-link.test".into(),
            image: Some("https://preview-above-link.test/og.png".into()),
            icon: None,
        },
    );
    // Push the link down near the bottom of the viewport so the URL pill
    // sits below it and the taller OG preview flips above it.
    let markdown = format!(
        "{}\n\nCheck [the post]({url}) right here.",
        "Filler paragraph line to push the link near the bottom.\n\n".repeat(12)
    );
    let mut surface = surface_with(&markdown);
    surface.set_viewport(Rect::new(0.0, 0.0, 1000.0, 520.0));
    let width = surface.conversation_rect().w;
    surface.rebuild_messages(width);
    let point = point_on(&surface, url);
    let union = show_card(&mut surface, point);
    let panel = surface
        .link_card
        .panel_rect()
        .expect("OG preview panel is drawn");
    assert!(
        panel.y + panel.h <= point.1,
        "OG preview ({panel:?}) should sit above the link ({point:?})"
    );
    assert!(
        union.contains(point.0, point.1),
        "link sits inside the combined hover rect so moving between panel and pill keeps it open"
    );

    let before = opened().len();
    assert!(surface.mouse_down(point.0, point.1));
    surface.mouse_up();
    assert_eq!(opened().len(), before + 1);
    assert_eq!(opened().last().map(String::as_str), Some(url));
}

/// A placeholder can become a favicon or give its space back to the label.
#[test]
fn link_icon_slot_shows_placeholder_only_while_loading_and_collapses_on_failure() {
    use crate::link_preview::{
        LEAD, Preview, insert_failed_for_test, insert_for_test, insert_pending_for_test,
    };
    let pending_url = "https://icon-lifecycle.test/pending";
    let no_icon_url = "https://icon-lifecycle.test/no-icon";
    let failed_url = "https://icon-lifecycle.test/failed";
    let icon_url = "https://icon-lifecycle.test/favicon.png";

    // 1. Head fetch in flight: written link reserves icon room and shows placeholder.
    insert_pending_for_test(pending_url);
    let mut surface = surface_with(&format!("See [Showcase]({pending_url}) and {pending_url}."));
    let text = &surface.message_layouts[0].blocks[0].text;
    assert!(
        text.contains(&format!("{LEAD}Showcase")),
        "pending link must reserve icon room right away: {text:?}"
    );
    assert!(matches!(
        crate::link_icon_slot(pending_url, &surface.images),
        crate::IconSlot::Loading
    ));

    // 2. Head arrived with an icon URL whose download is still pending: stay on placeholder.
    insert_for_test(
        pending_url,
        Preview {
            title: Some("Showcase".into()),
            site: "icon-lifecycle.test".into(),
            icon: Some(icon_url.into()),
            ..Preview::default()
        },
    );
    let result = std::sync::Arc::new(std::sync::Mutex::new(None));
    surface.images.insert(
        icon_url.to_owned(),
        crate::ImageLoad {
            link_icon: false,
            pending: Some(result.clone()),
            ready: None,
            failed: false,
        },
    );
    surface.maintain_link_previews(Instant::now());
    let width = surface.conversation_rect().w;
    surface.rebuild_messages(width);
    assert!(surface.images[icon_url].link_icon);
    assert!(matches!(
        crate::link_icon_slot(pending_url, &surface.images),
        crate::IconSlot::Loading
    ));

    // 3. The failed image invalidates layout even though the page title did not change.
    *result.lock().unwrap() = Some(Err("no image".into()));
    assert!(surface.maintain_images());
    assert!(surface.messages_dirty);
    surface.rebuild_messages(width);
    let block = &surface.message_layouts[0].blocks[0];
    assert_eq!(block.text, "See Showcase and Showcase.");
    assert_eq!(block.links.len(), 2);
    assert!(block.links.iter().all(|link| link.url == pending_url));
    point_on(&surface, pending_url);
    assert!(!surface.maintain_images());
    assert!(matches!(
        crate::link_icon_slot(pending_url, &surface.images),
        crate::IconSlot::Hidden
    ));

    // 4. A title still replaces the bare URL when there is no icon.
    insert_for_test(
        no_icon_url,
        Preview {
            title: Some("Plain".into()),
            site: "icon-lifecycle.test".into(),
            icon: None,
            ..Preview::default()
        },
    );
    assert!(matches!(
        crate::link_icon_slot(no_icon_url, &surface.images),
        crate::IconSlot::Hidden
    ));
    assert_eq!(
        surface_with(no_icon_url).message_layouts[0].blocks[0].text,
        "Plain"
    );

    // 5. A failed page lookup leaves the written label clickable.
    insert_failed_for_test(failed_url);
    let failed_surface = surface_with(&format!("See [Broken]({failed_url})."));
    let failed_text = &failed_surface.message_layouts[0].blocks[0].text;
    assert_eq!(failed_text, "See Broken.");
    point_on(&failed_surface, failed_url);
    assert!(matches!(
        crate::link_icon_slot(failed_url, &surface.images),
        crate::IconSlot::Hidden
    ));
}

#[test]
fn a_decoded_icon_replaces_the_placeholder_without_reflow() {
    use crate::link_preview::{LEAD, Preview, insert_for_test};
    let url = "https://loaded-icon.test/page";
    let icon = "https://loaded-icon.test/icon.png";
    insert_for_test(
        url,
        Preview {
            icon: Some(icon.into()),
            ..Preview::default()
        },
    );
    let mut surface = surface_with(&format!("[Guide]({url})"));
    let png = koru_clipboard::png(1, 1, &[255; 4]).unwrap();
    let result = crate::decode_image(&png);
    surface.images.insert(
        icon.into(),
        crate::ImageLoad {
            link_icon: true,
            pending: Some(std::sync::Arc::new(std::sync::Mutex::new(Some(result)))),
            ready: None,
            failed: false,
        },
    );
    assert!(surface.maintain_images());
    assert!(!surface.messages_dirty);
    assert!(matches!(
        crate::link_icon_slot(url, &surface.images),
        crate::IconSlot::Ready(_)
    ));
    assert_eq!(
        surface.message_layouts[0].blocks[0].text,
        format!("{LEAD}Guide")
    );
}

#[test]
fn table_links_start_at_the_cell_edge_and_keep_their_targets_without_icons() {
    use crate::link_preview::{LEAD, Preview, insert_failed_for_test, insert_for_test};
    let failed = "https://table-icons.test/failed";
    let iconless = "https://table-icons.test/iconless";
    let titled = "https://table-icons.test/title";
    insert_failed_for_test(failed);
    insert_for_test(iconless, Preview::default());
    insert_for_test(
        titled,
        Preview {
            title: Some("libkrun".into()),
            icon: Some("https://table-icons.test/favicon.ico".into()),
            ..Preview::default()
        },
    );
    let surface = surface_with(&format!(
        "| MicroVM | Best fit |\n| --- | --- |\n| [Firecracker]({failed}) | Cloud |\n| [OpenVMM]({iconless}) | Desktop |\n| {titled} | Embedded |"
    ));
    let grid = surface.message_layouts[0].blocks[0].table.as_ref().unwrap();
    assert!(!grid.reading_text().contains(LEAD));
    for (index, (name, url)) in [
        ("Firecracker", failed),
        ("OpenVMM", iconless),
        ("libkrun", titled),
    ]
    .into_iter()
    .enumerate()
    {
        assert_eq!(grid.parsed.rows[index][0].text, name);
        let link = &grid.links[index + 1][0][0];
        assert_eq!(link.range, 0..name.len());
        assert_eq!(link.url, url);
        point_on(&surface, url);
    }
}

/// **A local folder's card reveals it in Explorer/Finder and opens it in a
/// terminal** (Steven, 2026-12-18 & 2026-12-22): a path to a folder on this
/// computer gets a third button right of *open*; pressing *open* reveals the
/// folder in the OS file manager instead of trying to open a directory as a
/// file tab, and pressing the shell button asks the host for the person's usual
/// shell in that folder. A file's card keeps its two buttons.
#[test]
fn a_local_folder_card_reveals_in_explorer_and_opens_a_terminal_there() {
    let root = std::env::temp_dir().join(format!("koru-link-card-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&root).unwrap();
    let file = root.join("notes.txt");
    std::fs::write(&file, "notes").unwrap();
    let (folder, file) = (
        root.to_string_lossy().into_owned(),
        file.to_string_lossy().into_owned(),
    );
    let mut surface = surface_with(&format!("The folder: `{folder}`\n\nThe notes: `{file}`"));
    surface.offer_reveal_paths(true);

    let file_point = point_on(&surface, &surface_url(&surface, &file));
    show_card(&mut surface, file_point);
    let names = surface
        .link_card_buttons()
        .iter()
        .map(|(_, name)| *name)
        .collect::<Vec<_>>();
    assert_eq!(names, vec!["Copy link", "Open link"], "a file has no shell");
    surface.link_card.hide();

    let point = point_on(&surface, &surface_url(&surface, &folder));
    let card = show_card(&mut surface, point);
    let buttons = surface.link_card_buttons();
    let names = buttons.iter().map(|(_, name)| *name).collect::<Vec<_>>();
    assert_eq!(
        names,
        vec![
            "Copy link",
            koru_i18n::t(surface.lang, reveal_label_key()),
            "Open in terminal",
        ]
    );
    let (open, shell) = (buttons[1].0, buttons[2].0);
    assert!(shell.x > open.x, "right of open");
    assert!(card.contains(middle(shell).0, middle(shell).1));

    // Pressing the external-open button on a folder reveals it in the OS file
    // manager instead of opening it as a file tab.
    let (ox, oy) = middle(open);
    surface.mouse_move(ox, oy);
    assert!(surface.mouse_down(ox, oy));
    surface.mouse_up();
    assert_eq!(
        surface.take_reveal_path_request(),
        Some(std::path::PathBuf::from(&folder))
    );
    assert!(
        surface.take_attachment_open_request().is_none(),
        "a folder must not be handed to the file viewer"
    );
    assert!(opened().is_empty(), "nothing goes to the browser");

    // Re-open card and press the shell button -> opens terminal in folder.
    show_card(&mut surface, point);
    let (sx, sy) = middle(surface.link_card_buttons()[2].0);
    surface.mouse_move(sx, sy);
    assert!(surface.mouse_down(sx, sy));
    surface.mouse_up();
    assert_eq!(
        surface.take_open_terminal_request(),
        Some(crate::OpenTerminal {
            directory: std::path::PathBuf::from(&folder),
            program: String::new(),
        })
    );
    assert!(surface.link_card_buttons().is_empty(), "the card goes");
    assert!(opened().is_empty(), "nothing goes to the browser");
    let _ = std::fs::remove_dir_all(&root);
}
