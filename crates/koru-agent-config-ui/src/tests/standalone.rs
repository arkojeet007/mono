// SPDX-License-Identifier: MPL-2.0

//! **The control with no API behind it** (QUESTIONS O42): a host that is
//! plain data — two agents, a draft, a list of favorites — drives the model
//! picker and the approval-mode list through their whole public surface:
//! opening, searching, the keyboard, the pointer, every kind of choice, a
//! ☆, the agent settings, and the locked states; then draws both and reads
//! what they declare. This crate cannot link a reader, a client or the AI
//! stack (`dependency.rs`), so passing is the proof that the control works
//! standalone. No window, no GPU, no disk.

use koru_draw::brand::ProfileMark;
use koru_draw::el::Role;
use koru_draw::geometry::Rect;
use koru_draw::icons;
use koru_draw::inspect;
use koru_draw::text::TextEngine;
use koru_i18n::Lang;
use koru_ui::tooltip::Tooltip;
use vello::Scene;
use vello::kurbo::Affine;
use winit::keyboard::{Key, ModifiersState, NamedKey};

use crate::effort::{Effort, Level, Levels};
use crate::modes::{self, ModeList, ModeOffer, NewChatPermission};
use crate::picker::elements;
use crate::picker::{
    Agent, Applies, Context, Current, DEFAULT_MODEL, FavoriteModel, FooterOffer, Inputs, Listing,
    ModelPicker, ModelRecord, Outcome, Picker, PickerState, Place, RailEntry, Readiness, Row,
};

fn words(key: koru_i18n::Key) -> &'static str {
    koru_i18n::t(Lang::En, key)
}

fn model(id: &'static str, group: &'static str, name: &'static str) -> ModelRecord<'static> {
    ModelRecord {
        id,
        group,
        name: Some(name),
        description: None,
        group_name: None,
        legacy: false,
        context: None,
    }
}

/// The catalog a host would have read from somewhere: an agent with
/// grouped models — one with a longer window, one older — and an agent that
/// is not installed.
fn catalog() -> Vec<ModelRecord<'static>> {
    let mut opus = model("opus", "anthropic", "Opus");
    opus.context = Some("opus[1m]");
    let mut old = model("claude-2", "anthropic", "Claude 2");
    old.legacy = true;
    vec![
        model(DEFAULT_MODEL, "anthropic", "Default (recommended)"),
        opus,
        model("sonnet", "anthropic", "Sonnet"),
        model("haiku", "small", "Haiku"),
        old,
    ]
}

/// **A host that is data**: what is chosen, the favorites, what it was
/// asked for, and what the choosing applies to.
struct Host {
    models: Vec<ModelRecord<'static>>,
    provider: String,
    model: String,
    effort: Effort,
    fast: bool,
    long: bool,
    favorites: Vec<FavoriteModel>,
    applies: Applies,
    asked: Vec<String>,
    accounts: Vec<crate::picker::AgentAccounts<String>>,
    /// Another ready agent, and the conversation may move to it.
    handoff: bool,
    /// Optional custom anchor/viewport placement for geometry tests.
    place: Option<Place>,
    /// The switch the footer offers, and whether it was pressed.
    switch: Option<crate::picker::SwitchOffer>,
    switched: bool,
    /// Kimi, signed out, on the rail.
    signed_out: bool,
    /// The chat's context use, for the *Context* row.
    report: Option<crate::picker::report::Report>,
    /// Additional ready agents for multi-page rail tests.
    extra_agents: Vec<(&'static str, &'static str)>,
}

impl Host {
    fn new() -> Self {
        Self {
            models: catalog(),
            provider: "claude".into(),
            model: "opus".into(),
            effort: Effort::Default,
            fast: false,
            long: false,
            favorites: vec![FavoriteModel::new("claude", "sonnet")],
            applies: Applies::NextTask,
            asked: Vec::new(),
            accounts: Vec::new(),
            handoff: false,
            place: None,
            switch: None,
            switched: false,
            signed_out: false,
            report: None,
            extra_agents: Vec::new(),
        }
    }

    fn inputs(&self) -> Inputs<'_, String> {
        let offers_footer = self.model == "opus";
        let mut agents = vec![
            Agent {
                id: "claude".to_owned(),
                key: Some("claude"),
                label: "Claude",
                mark: ProfileMark::Glyph(icons::ROBOT),
                readiness: Some(Readiness::Ready),
                hidden: false,
                listing: Listing::Listed(self.models.clone()),
            },
            Agent {
                id: "missing".to_owned(),
                key: Some("missing"),
                label: "Missing",
                mark: ProfileMark::Glyph(icons::ROBOT),
                readiness: Some(Readiness::NotInstalled),
                hidden: false,
                listing: Listing::Loading,
            },
        ];
        if self.handoff {
            agents.push(Agent {
                id: "codex".to_owned(),
                key: Some("codex"),
                label: "Codex",
                mark: ProfileMark::Glyph(icons::ROBOT),
                readiness: Some(Readiness::Ready),
                hidden: false,
                listing: Listing::Listed(self.models.clone()),
            });
        }
        if self.signed_out {
            agents.push(Agent {
                id: "kimi".to_owned(),
                key: Some("kimi"),
                label: "Kimi",
                mark: ProfileMark::Glyph(icons::ROBOT),
                readiness: Some(Readiness::SignedOut),
                hidden: false,
                listing: Listing::Loading,
            });
        }
        for &(id, label) in &self.extra_agents {
            agents.push(Agent {
                id: id.to_owned(),
                key: Some(id),
                label,
                mark: ProfileMark::Glyph(icons::ROBOT),
                readiness: Some(Readiness::Ready),
                hidden: false,
                listing: Listing::Listed(self.models.clone()),
            });
        }
        Inputs {
            report: self.report.clone(),
            accounts: self.accounts.clone(),
            lang: Lang::En,
            agents,
            builtin: None,
            current: Some(Current {
                provider: &self.provider,
                model: &self.model,
                effort: self.effort,
            }),
            applies: self.applies,
            allowed: None,
            handoff: self.handoff,
            switch: self.switch.clone(),
            preferred: None,
            favorites: &self.favorites,
            manage: true,
            footer: FooterOffer {
                levels: offers_footer.then(|| Levels::Levels {
                    values: vec![Level::Low, Level::Medium, Level::High],
                    default: Some(Level::Medium),
                    supports_off: false,
                }),
                fast: offers_footer.then_some(self.fast),
                context: offers_footer.then_some(Context {
                    tokens: 1_000_000,
                    long: self.long,
                }),
            },
            place: self.place.unwrap_or(Place {
                anchor: Rect::new(600.0, 640.0, 120.0, 28.0),
                viewport: Rect::new(0.0, 0.0, 900.0, 700.0),
                width: 360.0,
            }),
        }
    }

    /// Carry out what the person chose, as a Bot's settings would on its
    /// draft.
    fn apply(&mut self, outcome: Outcome<String>) {
        match outcome {
            Outcome::Model { provider, model } => {
                self.provider = provider;
                self.long = model.ends_with("[1m]");
                self.model = model.trim_end_matches("[1m]").to_owned();
            }
            Outcome::Level(level) => self.effort = level,
            Outcome::Fast(on) => self.fast = on,
            Outcome::Context(long) => self.long = long,
            Outcome::Favorites(next) => self.favorites = next,
            Outcome::Catalog(agent) | Outcome::Refresh(agent) => self.asked.push(agent),
            Outcome::Switch => self.switched = true,
            Outcome::SwitchNote(on) => {
                if let Some((_, note)) = self.switch.as_mut().and_then(|s| s.note.as_mut()) {
                    *note = on;
                }
            }
            Outcome::BuiltinModel(_)
            | Outcome::EffortLocked
            | Outcome::Setup
            | Outcome::Account { .. }
            | Outcome::AddAccount(_)
            | Outcome::SignIn(_)
            | Outcome::RailAgent(_)
            | Outcome::Compact => {}
        }
    }
}

/// The picker's lent parts, kept by the host beside its data.
struct Lent {
    state: PickerState<String>,
    open: bool,
    tooltip: Tooltip,
    engine: TextEngine,
    pointer: (f32, f32),
}

impl Lent {
    fn new() -> Self {
        let mut engine = TextEngine::new();
        Self {
            state: PickerState::new(&mut engine),
            open: false,
            tooltip: Tooltip::default(),
            engine,
            pointer: (0.0, 0.0),
        }
    }
}

/// One call, its outcomes carried out, and what it still owed finished:
/// the loop every host runs. Returns the call's answer and its outcomes.
fn run<R>(
    host: &mut Host,
    lent: &mut Lent,
    f: impl FnOnce(&mut ModelPicker<'_, '_, String>) -> R,
) -> (R, Vec<Outcome<String>>) {
    let result = {
        let inputs = host.inputs();
        let mut view = ModelPicker::new(
            &inputs,
            &mut lent.state,
            &mut lent.open,
            &mut lent.tooltip,
            &mut lent.engine,
            lent.pointer,
        );
        f(&mut view)
    };
    let mut seen = Vec::new();
    loop {
        for outcome in lent.state.take_outcomes() {
            seen.push(outcome.clone());
            host.apply(outcome);
        }
        if !lent.state.pending() {
            break;
        }
        let inputs = host.inputs();
        ModelPicker::new(
            &inputs,
            &mut lent.state,
            &mut lent.open,
            &mut lent.tooltip,
            &mut lent.engine,
            lent.pointer,
        )
        .resume();
    }
    (result, seen)
}

fn read<R>(host: &Host, lent: &Lent, f: impl FnOnce(Picker<'_, '_, String>) -> R) -> R {
    let inputs = host.inputs();
    f(Picker::new(&inputs, &lent.state, lent.open))
}

fn key(host: &mut Host, lent: &mut Lent, key: Key) -> (Option<bool>, Vec<Outcome<String>>) {
    run(host, lent, |view| {
        view.key(&key, None, ModifiersState::empty())
    })
}

fn typed(host: &mut Host, lent: &mut Lent, text: &str) {
    for ch in text.chars() {
        let text = ch.to_string();
        run(host, lent, |view| {
            view.key(
                &Key::Character(text.clone().into()),
                Some(&text),
                ModifiersState::empty(),
            )
        });
    }
}

/// A press at the centre of the element keyed `target` in the frame a
/// press reads.
fn press(
    host: &mut Host,
    lent: &mut Lent,
    target: koru_draw::el::Key,
) -> (Option<bool>, Vec<Outcome<String>>) {
    let at = read(host, lent, |picker| {
        let (_, _, frame) = picker.frame().expect("open");
        let rect = frame.node(target).expect("drawn").rect;
        (rect.x + rect.w * 0.5, rect.y + rect.h * 0.5)
    });
    run(host, lent, |view| view.mouse_down(at.0, at.1))
}

fn open(host: &mut Host, lent: &mut Lent) {
    lent.open = true;
    run(host, lent, |view| view.reset());
}

#[test]
fn a_host_of_plain_data_opens_searches_and_chooses_with_the_keyboard() {
    let (mut host, mut lent) = (Host::new(), Lent::new());
    open(&mut host, &mut lent);
    // Favorites lead the rail and the picker opens on them.
    let rail = read(&host, &lent, |picker| picker.rail());
    assert_eq!(
        rail,
        [
            RailEntry::Favorites,
            RailEntry::Agent("claude".to_owned()),
            RailEntry::Agent("missing".to_owned()),
        ]
    );
    assert_eq!(
        read(&host, &lent, |picker| picker.entry()),
        Some(RailEntry::Favorites)
    );

    // A query spans every agent, under a heading each.
    typed(&mut host, &mut lent, "haik");
    let rows = read(&host, &lent, |picker| picker.rows());
    let claude = RailEntry::Agent("claude".to_owned());
    let missing = RailEntry::Agent("missing".to_owned());
    // An agent that cannot run keeps its *Manage agent providers* in a
    // search, whatever the query: what the chat's picker has always done
    // (P1.8.PICKER.notes.md §8.1), pinned here as it is.
    assert_eq!(
        rows,
        [
            Row::EntryHeading(claude.clone()),
            Row::Found(claude.clone(), Box::new(Row::Model("haiku".into()))),
            Row::EntryHeading(missing.clone()),
            Row::Found(missing, Box::new(Row::ManageAgents)),
        ]
    );
    // Enter on the found row chooses it, and the picker stays open.
    let (handled, outcomes) = key(&mut host, &mut lent, Key::Named(NamedKey::Enter));
    assert_eq!(handled, Some(true));
    assert_eq!(
        outcomes,
        [Outcome::Model {
            provider: "claude".into(),
            model: "haiku".into()
        }]
    );
    assert_eq!(host.model, "haiku");
    assert!(lent.open, "the picker stays open (D66)");

    // Esc clears the query, then closes.
    key(&mut host, &mut lent, Key::Named(NamedKey::Escape));
    assert!(lent.open);
    assert!(read(&host, &lent, |picker| picker.query().is_empty()));
    key(&mut host, &mut lent, Key::Named(NamedKey::Escape));
    assert!(!lent.open);
}

#[test]
fn every_kind_of_choice_comes_back_as_an_outcome() {
    let (mut host, mut lent) = (Host::new(), Lent::new());
    open(&mut host, &mut lent);
    // The agent's mark shows its list; its models are listed, so nothing
    // is asked for.
    let (_, outcomes) = press(
        &mut host,
        &mut lent,
        elements::mark_key(&RailEntry::Agent("claude".to_owned())),
    );
    assert!(outcomes.is_empty(), "{outcomes:?}");
    assert_eq!(
        read(&host, &lent, |picker| picker.entry()),
        Some(RailEntry::Agent("claude".to_owned()))
    );
    // Opus, chosen by the pointer: its footer offers levels, Fast and a
    // longer window.
    let opus = read(&host, &lent, |picker| {
        let rows = picker.rows();
        let index = rows
            .iter()
            .position(|row| *row == Row::Model("opus".into()))
            .unwrap();
        let spec = picker.spec();
        spec.list[index].key.unwrap()
    });
    host.model = "sonnet".into();
    let (_, outcomes) = press(&mut host, &mut lent, opus);
    assert_eq!(
        outcomes,
        [Outcome::Model {
            provider: "claude".into(),
            model: "opus".into()
        }]
    );
    let (_, outcomes) = press(
        &mut host,
        &mut lent,
        elements::segment_key(Effort::Level(Level::High)),
    );
    assert_eq!(outcomes, [Outcome::Level(Effort::Level(Level::High))]);
    let (_, outcomes) = press(&mut host, &mut lent, elements::FAST_KEY);
    assert_eq!(outcomes, [Outcome::Fast(true)]);
    let (_, outcomes) = press(&mut host, &mut lent, elements::CONTEXT_KEY);
    assert_eq!(outcomes, [Outcome::Context(true)]);
    let (_, outcomes) = press(&mut host, &mut lent, elements::REFRESH_KEY);
    assert_eq!(outcomes, [Outcome::Refresh("claude".into())]);
    lent.state.refresh_started("claude".into());
    assert_eq!(
        read(&host, &lent, |picker| picker.rows()),
        [Row::Note(words(koru_i18n::Key::TerminalChecking).into())]
    );
    lent.state.refresh_answered(&"claude".to_owned());

    // A ☆ stars without choosing; the host stores the whole list.
    let star = read(&host, &lent, |picker| {
        picker
            .spec()
            .list
            .iter()
            .find(|row| row.label == "Haiku")
            .and_then(|row| row.star.as_ref().map(|star| star.key))
            .unwrap()
    });
    let (_, outcomes) = press(&mut host, &mut lent, star);
    assert_eq!(
        outcomes,
        [Outcome::Favorites(vec![
            FavoriteModel::new("claude", "sonnet"),
            FavoriteModel::new("claude", "haiku"),
        ])]
    );
    assert_eq!(host.favorites.len(), 2);

    // An agent that cannot run says so and offers the host's settings.
    press(
        &mut host,
        &mut lent,
        elements::mark_key(&RailEntry::Agent("missing".to_owned())),
    );
    assert_eq!(
        host.asked,
        ["claude", "missing"],
        "its models were asked for"
    );
    let rows = read(&host, &lent, |picker| picker.rows());
    assert_eq!(
        rows,
        [
            Row::Note(words(koru_i18n::Key::TerminalNotInstalled).into()),
            Row::ManageAgents
        ]
    );
    let (_, outcomes) = run(&mut host, &mut lent, |view| view.choose_row(1));
    assert_eq!(outcomes, [Outcome::Setup]);
    assert!(!lent.open, "the picker closes for the settings");
}

#[test]
fn a_begun_conversation_locks_what_its_host_says_and_a_next_task_never_does() {
    let (mut host, mut lent) = (Host::new(), Lent::new());
    host.applies = Applies::Conversation {
        begun: true,
        agent_begun: true,
        model_locked: true,
        effort_locked: true,
    };
    open(&mut host, &mut lent);
    let picker_rail = read(&host, &lent, |picker| {
        (picker.rail_hidden(), picker.marks())
    });
    assert!(picker_rail.0 && picker_rail.1.is_empty(), "no rail");
    let (rows, choosable) = read(&host, &lent, |picker| {
        let rows = picker.rows();
        let choosable = picker.choosable(&rows);
        (rows, choosable)
    });
    assert_eq!(rows[0], Row::Default);
    assert!(
        rows.iter()
            .zip(&choosable)
            .all(|(row, can)| !can || *row == Row::LegacyToggle),
        "no model to move to; only the older ones can be shown"
    );
    let (_, outcomes) = press(
        &mut host,
        &mut lent,
        elements::segment_key(Effort::Level(Level::High)),
    );
    assert_eq!(outcomes, [Outcome::EffortLocked]);
    let locked = read(&host, &lent, |picker| {
        let geometry = picker.geometry().unwrap();
        let strip = geometry.strip.unwrap();
        picker.tooltip_at(&geometry, strip.x + 4.0, strip.y + 4.0)
    });
    assert_eq!(
        locked.map(|tip| tip.label).as_deref(),
        Some(words(koru_i18n::Key::AiEffortLockedAfterStart))
    );

    // A Bot's next task: the same picker, every row of a ready agent free.
    host.applies = Applies::NextTask;
    let (rows, choosable) = read(&host, &lent, |picker| {
        let rows = picker.rows();
        let choosable = picker.choosable(&rows);
        (rows, choosable)
    });
    assert!(!rows.is_empty() && choosable.iter().any(|can| *can));
}

/// **A begun conversation that may be handed over** (a Bot's chat,
/// 2026-12-01): the rail stays; its own agent stays as locked as its host
/// says, and another ready agent's models — *Default* too — can be chosen.
#[test]
fn a_handoff_host_offers_another_agents_models_in_a_begun_conversation() {
    let (mut host, mut lent) = (Host::new(), Lent::new());
    host.handoff = true;
    host.applies = Applies::Conversation {
        begun: true,
        agent_begun: true,
        model_locked: true,
        effort_locked: true,
    };
    open(&mut host, &mut lent);
    let (hidden, marks) = read(&host, &lent, |picker| {
        (picker.rail_hidden(), picker.marks())
    });
    assert!(!hidden);
    assert!(marks.contains(&RailEntry::Agent("codex".to_owned())));
    let choosable = |host: &Host, lent: &Lent| {
        read(host, lent, |picker| {
            let rows = picker.rows();
            let choosable = picker.choosable(&rows);
            rows.into_iter().zip(choosable).collect::<Vec<_>>()
        })
    };
    press(
        &mut host,
        &mut lent,
        elements::mark_key(&RailEntry::Agent("codex".to_owned())),
    );
    let rows = choosable(&host, &lent);
    assert!(
        rows.iter().any(|(row, can)| *row == Row::Default && *can),
        "another agent's Default starts its new session"
    );
    assert!(
        rows.iter()
            .filter(|(row, _)| matches!(row, Row::Model(..)))
            .all(|(_, can)| *can)
    );
    press(
        &mut host,
        &mut lent,
        elements::mark_key(&RailEntry::Agent("claude".to_owned())),
    );
    assert!(
        choosable(&host, &lent)
            .iter()
            .all(|(row, can)| !can || *row == Row::LegacyToggle),
        "its own agent stays as its host locks it"
    );
}

/// **The switch row** (2026-12-01: "there should be an explicit switch
/// button"): the note toggle turns, and *Switch* is its own outcome.
#[test]
fn the_switch_row_turns_its_note_and_switches() {
    let (mut host, mut lent) = (Host::new(), Lent::new());
    host.switch = Some(crate::picker::SwitchOffer {
        label: "Switch to Sonnet".into(),
        note: Some(("Handoff note from Opus".into(), true)),
        note_hint: Some("Opus writes a note for the next agent.".into()),
    });
    open(&mut host, &mut lent);
    let switch = read(&host, &lent, |picker| picker.switch_spec()).unwrap();
    // The popover's last band: under the list, its footer and its sections.
    let (bar, list) = read(&host, &lent, |picker| {
        let (_, _, frame) = picker.frame().unwrap();
        (
            frame.node(elements::SWITCH_KEY).unwrap().rect,
            frame.node(elements::LIST_KEY).unwrap().rect,
        )
    });
    let panel = read(&host, &lent, |picker| picker.geometry().unwrap().panel);
    assert!(bar.y > list.y + list.h, "under the list");
    assert!(
        panel.y + panel.h - (bar.y + bar.h) < 24.0,
        "at the popover's foot: {bar:?} in {panel:?}"
    );
    assert_eq!(switch.label, "Switch to Sonnet");
    assert!(switch.note.unwrap().on);
    press(&mut host, &mut lent, elements::NOTE_KEY);
    assert_eq!(
        host.switch.as_ref().unwrap().note.as_ref().unwrap().1,
        false
    );
    assert!(!host.switched);
    press(&mut host, &mut lent, elements::SWITCH_KEY);
    assert!(host.switched);
}

#[test]
fn both_controls_draw_inside_their_shells_and_declare_their_buttons() {
    let (mut host, mut lent) = (Host::new(), Lent::new());
    open(&mut host, &mut lent);
    press(
        &mut host,
        &mut lent,
        elements::mark_key(&RailEntry::Agent("claude".to_owned())),
    );
    let capture = inspect::Frame::begin(
        1,
        Affine::IDENTITY,
        vello::kurbo::Rect::new(0.0, 0.0, 900.0, 700.0),
    );
    let mut scene = Scene::new();
    run(&mut host, &mut lent, |view| {
        view.draw(&mut scene, Affine::IDENTITY)
    });
    let snapshot = capture.finish();
    let records = &snapshot.records;
    let shell = records
        .iter()
        .position(|record| record.name == "Popover surface")
        .expect("the popover");
    let under = |mut index: usize| loop {
        match records[index].parent {
            Some(parent) if parent == shell => return true,
            Some(parent) => index = parent,
            None => return index == shell,
        }
    };
    assert!(records.len() > 50);
    assert!(
        (0..records.len()).all(under),
        "everything inside the popover"
    );
    let (diagnostics, buttons) = read(&host, &lent, |picker| {
        let (_, _, frame) = picker.frame().unwrap();
        fn count(nodes: &[koru_draw::el::SemNode]) -> usize {
            nodes
                .iter()
                .map(|node| usize::from(node.role == Role::Button) + count(&node.children))
                .sum()
        }
        (frame.diagnostics.len(), count(&frame.semantics()))
    });
    assert_eq!(diagnostics, 0);
    // Favorites, two agents, the +, ↻, three levels, Fast and the window.
    assert_eq!(buttons, 3 + 1 + 1 + 3 + 2);

    // The approval-mode list, from the agent's own mode ids.
    let offers = [
        ModeOffer {
            id: "default",
            name: Some("Manual"),
            description: None,
        },
        ModeOffer {
            id: "auto",
            name: None,
            description: None,
        },
        ModeOffer {
            id: "bypassPermissions",
            name: None,
            description: None,
        },
    ];
    let rows = modes::rows(Lang::En, "agent-claude", &offers);
    assert_eq!(
        modes::default_mode(
            "agent-claude",
            &offers,
            Some("default"),
            NewChatPermission::Manual,
            NewChatPermission::Manual,
        )
        .as_deref(),
        Some("default")
    );
    assert_eq!(
        modes::next_mode(&rows, Some("auto")).map(|row| row.id.as_str()),
        Some("default"),
        "Shift+Tab skips Full access"
    );
    let list = ModeList {
        lang: Lang::En,
        rows: &rows,
        current: Some("auto"),
        focus: Some(rows.len()),
        anchor: Rect::new(780.0, 640.0, 40.0, 28.0),
        viewport: Rect::new(0.0, 0.0, 900.0, 700.0),
        width: 360.0,
        pointer: (0.0, 0.0),
        footer: true,
    };
    let second = list.row_rect(1).unwrap();
    assert_eq!(
        list.row_at(second.x + 20.0, second.y + 10.0),
        Some(1),
        "the row the frame draws is the one a press finds"
    );
    let capture = inspect::Frame::begin(
        2,
        Affine::IDENTITY,
        vello::kurbo::Rect::new(0.0, 0.0, 900.0, 700.0),
    );
    let mut scene = Scene::new();
    list.draw(&mut scene, Affine::IDENTITY, &mut lent.engine);
    let snapshot = capture.finish();
    let panel = snapshot
        .records
        .iter()
        .position(|record| record.name == "FloatingPanel")
        .expect("the panel");
    assert!(
        snapshot
            .records
            .iter()
            .enumerate()
            .all(|(index, record)| index == panel || record.parent.is_some()),
        "everything inside the panel"
    );
}

/// **Each row wears its mode's color** (2026-11-10, ported with the move):
/// the control words the rows with the tone a send button takes for that
/// mode, so every host's list — a chat's, a Bot's — shows the same colors
/// for the same agent and mode, and the list's specs carry it to the icon.
#[test]
fn every_row_carries_its_modes_color_into_the_list() {
    use koru_ui::split_button::SplitTone;
    let offers = [
        "default",
        "acceptEdits",
        "plan",
        "auto",
        "bypassPermissions",
    ]
    .map(|id| ModeOffer {
        id,
        name: None,
        description: None,
    });
    let rows = modes::rows(Lang::En, "agent-claude", &offers);
    let tones: Vec<SplitTone> = rows.iter().map(|row| row.tone).collect();
    assert_eq!(
        tones,
        [
            SplitTone::Accent,
            SplitTone::Success,
            SplitTone::Accent,
            SplitTone::Neutral,
            SplitTone::Warning,
        ]
    );
    for row in &rows {
        assert_eq!(
            row.tone,
            modes::tone_of("agent-claude", &row.id),
            "{}",
            row.id
        );
    }
    assert_eq!(
        modes::tone_of("agent-codex", "auto-review"),
        SplitTone::Success
    );
    let list = ModeList {
        lang: Lang::En,
        rows: &rows,
        current: None,
        focus: None,
        anchor: Rect::new(780.0, 640.0, 40.0, 28.0),
        viewport: Rect::new(0.0, 0.0, 900.0, 700.0),
        width: 360.0,
        pointer: (0.0, 0.0),
        footer: false,
    };
    let spec_tones: Vec<SplitTone> = list.specs().iter().map(|spec| spec.tone).collect();
    assert_eq!(spec_tones, tones);
}

/// **A mode's color as inks** (Bots P1.8 §20): what the list's row and a
/// host's chip naming the chosen mode are drawn in — the icon in the mode's
/// color, the reading ink for a neutral mode; the title in the reading ink
/// but for *Full access*, which warns in both.
#[test]
fn a_modes_color_becomes_one_pair_of_inks() {
    use koru_draw::theme::Ink;
    use modes::elements::{ModeInks, mode_inks};
    let claude = |id: &str| {
        mode_inks(
            modes::tone_of("agent-claude", id),
            modes::is_full_access("agent-claude", id),
        )
    };
    let pair = |icon, title| ModeInks { icon, title };
    assert_eq!(claude("default"), pair(Ink::Accent, Ink::Primary));
    assert_eq!(claude("acceptEdits"), pair(Ink::Success, Ink::Primary));
    assert_eq!(claude("plan"), pair(Ink::Accent, Ink::Primary));
    assert_eq!(claude("auto"), pair(Ink::Primary, Ink::Primary));
    assert_eq!(claude("bypassPermissions"), pair(Ink::Notice, Ink::Notice));
    assert_eq!(claude("something-new"), pair(Ink::Accent, Ink::Primary));
}

/// Every node of a semantics tree, depth first.
fn every(nodes: &[koru_draw::el::SemNode]) -> Vec<&koru_draw::el::SemNode> {
    let mut all = Vec::new();
    for node in nodes {
        all.push(node);
        all.extend(every(&node.children));
    }
    all
}

/// **A screen reader hears the models and the modes** (P1.8.PICKER.notes.md
/// §1.6 item 8): the search field is a field, the list a list named by what
/// it lists, each row an item named as it reads — a favorite with its
/// agent, an older model with its tag — the current one selected and one
/// that cannot be chosen disabled; a heading a heading; the keyboard's row
/// the focus. The mode list likewise.
#[test]
fn both_controls_publish_their_rows_to_assistive_technology() {
    use koru_draw::el::Name;
    let (mut host, mut lent) = (Host::new(), Lent::new());
    open(&mut host, &mut lent);
    // On *Favorites*: a list named so, its row naming its agent.
    let (nodes, focus) = read(&host, &lent, |picker| {
        let (_, _, frame) = picker.frame().unwrap();
        assert_eq!(frame.diagnostics, [], "{:?}", frame.diagnostics);
        (frame.semantics(), picker.accessibility_focus())
    });
    let all = every(&nodes);
    let field = all
        .iter()
        .find(|node| node.role == Role::TextInput)
        .expect("the search field");
    assert_eq!(field.name, Some(Name::Key(koru_i18n::Key::AiModelSearch)));
    assert_eq!(focus, field.key, "the keyboard opens in the field");
    let list = all
        .iter()
        .find(|node| node.role == Role::List)
        .expect("the list");
    assert_eq!(
        list.name,
        Some(Name::Key(koru_i18n::Key::AiPickerFavorites))
    );
    assert_eq!(
        list.children
            .iter()
            .map(|item| (item.role, item.name.clone()))
            .collect::<Vec<_>>(),
        [(Role::ListItem, Some(Name::Text("Sonnet, Claude".into())))]
    );

    // On the agent: its name on the list, its groups' headings, the
    // current model selected, the older one tagged once expanded.
    press(
        &mut host,
        &mut lent,
        elements::mark_key(&RailEntry::Agent("claude".to_owned())),
    );
    let legacy = read(&host, &lent, |picker| {
        picker
            .rows()
            .iter()
            .position(|row| *row == Row::LegacyToggle)
            .unwrap()
    });
    run(&mut host, &mut lent, |view| view.choose_row(legacy));
    // The keyboard in the list, on a row.
    lent.state.focus = crate::picker::PickerFocus::List;
    key(&mut host, &mut lent, Key::Named(NamedKey::ArrowUp));
    let (nodes, focus, highlighted) = read(&host, &lent, |picker| {
        let (_, spec, frame) = picker.frame().unwrap();
        assert_eq!(frame.diagnostics, [], "{:?}", frame.diagnostics);
        let highlighted = picker
            .state
            .highlight
            .and_then(|index| spec.list[index].key);
        (frame.semantics(), picker.accessibility_focus(), highlighted)
    });
    let all = every(&nodes);
    let list = all.iter().find(|node| node.role == Role::List).unwrap();
    assert_eq!(list.name, Some(Name::Text("Claude".into())));
    let item = |name: &str| {
        list.children
            .iter()
            .find(|item| item.name == Some(Name::Text(name.into())))
            .unwrap_or_else(|| panic!("{name}: {:?}", list.children))
    };
    assert_eq!(item("Opus").selected, Some(true), "the current model");
    assert_eq!(item("Opus").role, Role::ListItem);
    assert!(!item("Opus").disabled);
    assert_eq!(item("Claude 2, Legacy").role, Role::ListItem);
    assert!(
        list.children
            .iter()
            .any(|node| node.role == Role::Heading && node.name == Some(Name::Text("Small".into()))),
        "the group's heading: {:?}",
        list.children
    );
    assert!(highlighted.is_some());
    assert_eq!(focus, highlighted, "the focus is the keyboard's row");

    // A begun conversation's locked rows are disabled, the current one
    // still selected.
    host.applies = Applies::Conversation {
        begun: true,
        agent_begun: true,
        model_locked: true,
        effort_locked: true,
    };
    let nodes = read(&host, &lent, |picker| picker.frame().unwrap().2.semantics());
    let all = every(&nodes);
    let opus = all
        .iter()
        .find(|node| node.name == Some(Name::Text("Opus".into())))
        .unwrap();
    assert!(opus.disabled && opus.selected == Some(true), "{opus:?}");

    // The mode list: a list of its modes, each named with its line, the
    // current one selected, the keyboard's row the focus.
    let offers = [
        ModeOffer {
            id: "default",
            name: None,
            description: None,
        },
        ModeOffer {
            id: "auto",
            name: None,
            description: None,
        },
    ];
    let rows = modes::rows(Lang::En, "agent-claude", &offers);
    let list = ModeList {
        lang: Lang::En,
        rows: &rows,
        current: Some("auto"),
        focus: Some(0),
        anchor: Rect::new(780.0, 640.0, 40.0, 28.0),
        viewport: Rect::new(0.0, 0.0, 900.0, 700.0),
        width: 360.0,
        pointer: (0.0, 0.0),
        footer: true,
    };
    let (_, frame) = list.frame();
    assert_eq!(frame.diagnostics, [], "{:?}", frame.diagnostics);
    let nodes = frame.semantics();
    assert_eq!(nodes.len(), 1);
    assert_eq!(nodes[0].role, Role::List);
    assert_eq!(nodes[0].name, Some(Name::Key(koru_i18n::Key::AiAgentAsks)));
    let ask = format!(
        "{}, {}",
        words(koru_i18n::Key::AiAgentModeAskFirst),
        words(koru_i18n::Key::AiAgentModeAskFirstHelp)
    );
    assert_eq!(nodes[0].children[0].name, Some(Name::Text(ask)));
    assert_eq!(nodes[0].children[0].selected, Some(false));
    assert_eq!(nodes[0].children[1].selected, Some(true));
    assert_eq!(list.focused_key(), nodes[0].children[0].key);
}

/// **An agent that is not ready says so in its rail mark's name**, which
/// is all a screen reader has of it — the mark is only dimmed. A ready
/// agent is its name alone (the first window run of Bots: every agent
/// listed with no mark of not being ready).
#[test]
fn a_rail_mark_names_an_agent_that_is_not_ready() {
    let (mut host, mut lent) = (Host::new(), Lent::new());
    open(&mut host, &mut lent);
    let names: Vec<(String, String)> = read(&host, &lent, |picker| {
        picker
            .spec()
            .marks
            .iter()
            .filter_map(|mark| match &mark.name {
                elements::MarkName::Content(name) => {
                    Some((format!("{:?}", mark.key), name.clone()))
                }
                elements::MarkName::Key(_) => None,
            })
            .collect()
    });
    let named = |label: &str| {
        names
            .iter()
            .find(|(_, name)| name.starts_with(label))
            .map(|(_, name)| name.clone())
            .unwrap_or_else(|| panic!("{label} on the rail: {names:?}"))
    };
    assert_eq!(named("Claude"), "Claude");
    assert_eq!(
        named("Missing"),
        format!("Missing, {}", words(koru_i18n::Key::TerminalNotInstalled))
    );
}

/// **The compact account strip sits in the provider header above the
/// models** (koru-ux.pen, Composer → *Agent Picker · Account strip*):
/// initial tiles in the order given, the active one ringed, with a single
/// caption line underneath showing *Name · Plan* and its tightest limit —
/// the window with the least left — and when that resets. A click on
/// another emits `Outcome::Account`, a click on the active one does
/// nothing, `+` emits `Outcome::AddAccount`, and the settings icon opens
/// setup.
#[test]
fn the_account_list_shows_each_tightest_limit_and_switches_the_chat() {
    use crate::picker::accounts::{ADD_KEY, SECTION, SETTINGS_KEY, row_key};
    use crate::picker::{AccountChoice, AccountLimit, AgentAccounts};
    let (mut host, mut lent) = (Host::new(), Lent::new());
    let limit = |label: &str, left: f32, resets: &str| AccountLimit {
        label: label.into(),
        left,
        amount: format!("{:.0}% left", left * 100.0),
        resets: Some(resets.into()),
        low: left < 0.2,
    };
    let choice = |id: Option<&str>, label: &str, active: bool, session: f32| AccountChoice {
        id: id.map(str::to_owned),
        label: label.into(),
        letter: label[..1].to_uppercase(),
        color: None,
        detail: Some("Max".into()),
        active,
        usable: true,
        limits: vec![
            limit("5 hours", session, "resets in 2h"),
            limit("Week", 0.46, "resets in 4d"),
        ],
        note: None,
    };
    open(&mut host, &mut lent);
    let without = read(&host, &lent, |picker| picker.frame().unwrap().0.panel.h);
    host.accounts = vec![AgentAccounts {
        agent: "claude".to_owned(),
        choices: vec![
            choice(Some("work"), "Work", true, 0.9),
            choice(Some("personal"), "Personal", false, 0.1),
            AccountChoice {
                limits: vec![],
                note: Some("Reading usage…".into()),
                ..choice(None, "Own login", false, 1.0)
            },
        ],
    }];
    let (with, list) = read(&host, &lent, |picker| {
        (
            picker.frame().unwrap().0.panel.h,
            picker.accounts_spec().unwrap(),
        )
    });
    assert!(with > without, "{with} > {without}");
    assert_eq!(list.provider_name, "Claude");
    let rows: Vec<_> = list
        .rows
        .iter()
        .map(|row| {
            (
                row.name.as_str(),
                row.selected,
                row.detail.as_deref(),
                row.limit.as_ref().map(|(_, amount)| amount.as_str()),
                row.usage_note.as_deref(),
                row.low,
            )
        })
        .collect();
    assert_eq!(
        rows,
        [
            // The week is tighter than the 5 hours: it is the one shown.
            (
                "Work",
                true,
                Some("Max"),
                Some("46% left · resets in 4d"),
                None,
                false
            ),
            // Here the 5 hours is, and it warns.
            (
                "Personal",
                false,
                Some("Max"),
                Some("10% left · resets in 2h"),
                None,
                true
            ),
            // No reading: why, in its place.
            (
                "Own login",
                false,
                Some("Max"),
                None,
                Some("Reading usage…"),
                false
            ),
        ]
    );
    assert_eq!(list.active_row().map(|row| row.name.as_str()), Some("Work"));
    // Above the search field.
    let (section, field) = read(&host, &lent, |picker| {
        let (geometry, _, frame) = picker.frame().unwrap();
        (frame.rect_of(SECTION).expect("drawn"), geometry.field)
    });
    assert!(
        section.y + section.h <= field.y,
        "{section:?} above {field:?}"
    );

    // The one in use: nothing. Another: this chat switches to it.
    let (_, outcomes) = press(&mut host, &mut lent, row_key(Some("work")));
    assert!(outcomes.is_empty());
    let (_, outcomes) = press(&mut host, &mut lent, row_key(Some("personal")));
    assert_eq!(
        outcomes,
        [Outcome::Account {
            provider: "claude".into(),
            account: Some("personal".into()),
        }]
    );
    let (_, outcomes) = press(&mut host, &mut lent, ADD_KEY);
    assert_eq!(outcomes, [Outcome::AddAccount("claude".into())]);
    // Header settings icon emits Setup and closes the picker.
    let (_, outcomes) = press(&mut host, &mut lent, SETTINGS_KEY);
    assert_eq!(outcomes, [Outcome::Setup]);
    assert!(!lent.open);
}

/// **An agent with no account shows how to sign in** (Steven, 2026-12-02;
/// the board *koru-bots-model-picker*): in the list's place, *No Kimi
/// account connected* and *Sign in to Kimi*, which asks the host to sign
/// it in. An account added in Koru that can run it takes the panel away.
#[test]
fn a_signed_out_agent_offers_its_sign_in_in_the_lists_place() {
    use crate::picker::sign_in::SIGN_IN_KEY;
    use crate::picker::{AccountChoice, AgentAccounts, RailEntry};
    let (mut host, mut lent) = (Host::new(), Lent::new());
    host.signed_out = true;
    open(&mut host, &mut lent);
    let kimi = crate::picker::elements::mark_key(&RailEntry::Agent("kimi".to_owned()));
    press(&mut host, &mut lent, kimi);
    let panel = read(&host, &lent, |picker| picker.sign_in_spec()).expect("the sign-in panel");
    assert_eq!(panel.title, "No Kimi account connected");
    assert_eq!(panel.button, "Sign in to Kimi");
    let (_, outcomes) = press(&mut host, &mut lent, SIGN_IN_KEY);
    assert_eq!(outcomes, [Outcome::SignIn("kimi".into())]);

    // An account that can run it: the list as usual.
    host.accounts = vec![AgentAccounts {
        agent: "kimi".to_owned(),
        choices: vec![AccountChoice {
            id: Some("work".into()),
            label: "Work".into(),
            letter: "W".into(),
            color: None,
            detail: None,
            active: true,
            usable: true,
            limits: vec![],
            note: None,
        }],
    }];
    assert!(read(&host, &lent, |picker| picker.sign_in_spec()).is_none());
}

/// **The *Context* row opens the context page** (Steven, 2026-12-02; the
/// board *koru-bots-model-picker*): the row at the popover's foot turns it
/// to the page — narrower, the window's use and *Compact now* — Escape
/// turns back to the models, and *Compact now* asks the host and closes.
#[test]
fn the_context_row_turns_to_its_page_and_compacts() {
    use crate::picker::report::{COMPACT_KEY, PAGE, PAGE_W, ROW, ROW_KEY, Report, ReportRow};
    let (mut host, mut lent) = (Host::new(), Lent::new());
    host.report = Some(Report {
        heading: "Context".into(),
        summary: "38% · 76k of 200k".into(),
        fraction: Some(0.38),
        counts: "76k of 200k tokens".into(),
        rows: vec![ReportRow {
            label: "Used".into(),
            value: "76k".into(),
            used: true,
        }],
        attached: Some("3 items attached".into()),
        compact: Some("Compact now".into()),
        open_name: "Context details".into(),
    });
    open(&mut host, &mut lent);
    let picker_w = read(&host, &lent, |picker| {
        let (geometry, _, frame) = picker.frame().unwrap();
        assert!(frame.rect_of(ROW).is_some(), "the row at the foot");
        geometry.panel.w
    });
    press(&mut host, &mut lent, ROW_KEY);
    let (w, page) = read(&host, &lent, |picker| {
        let (geometry, _, frame) = picker.frame().unwrap();
        (geometry.panel.w, frame.rect_of(PAGE).is_some())
    });
    assert!(page, "the page");
    assert_eq!(w, PAGE_W);
    assert_ne!(w, picker_w);
    // Escape: back to the models.
    key(&mut host, &mut lent, Key::Named(NamedKey::Escape));
    assert!(read(&host, &lent, |picker| picker
        .frame()
        .unwrap()
        .2
        .rect_of(ROW)
        .is_some()));
    assert!(lent.open);
    // Compact now: asked for, and the popover closes.
    press(&mut host, &mut lent, ROW_KEY);
    let (_, outcomes) = press(&mut host, &mut lent, COMPACT_KEY);
    assert_eq!(outcomes, [Outcome::Compact]);
    assert!(!lent.open);
}

/// **The note is a checkbox, and its (i) says what it does** (Steven,
/// 2026-12-02): the box and its words are one button, ticked while on;
/// pointing at the (i) raises the note's explanation.
#[test]
fn the_handoff_notes_info_explains_it() {
    use crate::picker::elements::{NOTE_INFO_KEY, NOTE_KEY};
    let (mut host, mut lent) = (Host::new(), Lent::new());
    host.switch = Some(crate::picker::SwitchOffer {
        label: "Switch to Sonnet".into(),
        note: Some(("Handoff note".into(), true)),
        note_hint: Some("Opus writes a note for the next agent.".into()),
    });
    open(&mut host, &mut lent);
    let (tip, ticked) = read(&host, &lent, |picker| {
        let (geometry, _, frame) = picker.frame().unwrap();
        let info = frame.node(NOTE_INFO_KEY).expect("the (i)").rect;
        let tip = picker
            .tooltip_at(&geometry, info.x + info.w * 0.5, info.y + info.h * 0.5)
            .expect("its tooltip");
        let ticked = frame
            .semantics()
            .iter()
            .flat_map(|node| std::iter::once(node).chain(node.children.iter()))
            .any(|node| node.key == Some(NOTE_KEY) && node.selected == Some(true));
        (tip, ticked)
    });
    assert_eq!(tip.label, "Opus writes a note for the next agent.");
    assert!(tip.wrap, "a sentence wraps");
    assert!(ticked, "the box and its words: one ticked button");
    // Pressing Enter while the switch footer is offered confirms the switch.
    let (_, outcomes) = key(&mut host, &mut lent, Key::Named(NamedKey::Enter));
    assert_eq!(outcomes, [Outcome::Switch]);
    assert!(host.switched);
}

#[test]
fn pressing_a_provider_on_the_rail_emits_rail_agent() {
    use crate::picker::RailEntry;
    let (mut host, mut lent) = (Host::new(), Lent::new());
    host.handoff = true;
    open(&mut host, &mut lent);
    let codex = crate::picker::elements::mark_key(&RailEntry::Agent("codex".to_owned()));
    let (_, outcomes) = press(&mut host, &mut lent, codex);
    assert!(
        outcomes.contains(&Outcome::RailAgent(Some("codex".into()))),
        "expected RailAgent(Some(\"codex\")), got {outcomes:?}"
    );
}

#[test]
fn popover_opened_above_stays_above_when_switching_to_a_shorter_agent() {
    use crate::picker::{AccountChoice, AgentAccounts, RailEntry};
    let (mut host, mut lent) = (Host::new(), Lent::new());
    host.handoff = true;
    host.accounts = vec![AgentAccounts {
        agent: "claude".to_owned(),
        choices: vec![AccountChoice {
            id: Some("work".into()),
            label: "Work".into(),
            letter: "W".into(),
            color: None,
            detail: Some("Max".into()),
            active: true,
            usable: true,
            limits: vec![],
            note: None,
        }],
    }];
    // Measure heights with and without Claude's account strip so we can place
    // the anchor where Claude must open above, while Codex alone would fit below.
    open(&mut host, &mut lent);
    let claude_h = read(&host, &lent, |picker| picker.geometry().unwrap().panel.h);
    let codex_key = crate::picker::elements::mark_key(&RailEntry::Agent("codex".to_owned()));
    press(&mut host, &mut lent, codex_key);
    let codex_h = read(&host, &lent, |picker| picker.geometry().unwrap().panel.h);
    assert!(
        claude_h > codex_h,
        "claude ({claude_h}) > codex ({codex_h})"
    );

    let anchor_y = 480.0;
    let anchor = Rect::new(200.0, anchor_y, 240.0, 32.0);
    // Viewport bottom gives enough room below for codex_h, but NOT for claude_h.
    let viewport_h = anchor.y + anchor.h + 6.0 + ((codex_h + claude_h) * 0.5) + 8.0;
    host.place = Some(Place {
        anchor,
        viewport: Rect::new(0.0, 0.0, 960.0, viewport_h),
        width: crate::picker::MAX_W,
    });

    // Reopen on Claude: does not fit below, so it opens above.
    open(&mut host, &mut lent);
    let claude_panel = read(&host, &lent, |picker| picker.geometry().unwrap().panel);
    assert!(
        claude_panel.y + claude_panel.h <= anchor.y,
        "Claude should open above anchor: {claude_panel:?} vs {anchor:?}"
    );

    // Switch to Codex (shorter, would fit below): MUST stay above the anchor.
    press(&mut host, &mut lent, codex_key);
    let codex_panel = read(&host, &lent, |picker| picker.geometry().unwrap().panel);
    assert!(
        codex_panel.y + codex_panel.h <= anchor.y,
        "Codex must stay above after opening above: {codex_panel:?} vs {anchor:?}"
    );

    // Close and reopen directly on Codex (no account strip): fresh open fits below.
    host.provider = "codex".into();
    host.model = DEFAULT_MODEL.into();
    open(&mut host, &mut lent);
    let reopened_codex = read(&host, &lent, |picker| picker.geometry().unwrap().panel);
    assert!(
        reopened_codex.y >= anchor.y + anchor.h,
        "fresh open on Codex should fit below: {reopened_codex:?} vs {anchor:?}"
    );
}

#[test]
fn rail_tooltips_on_second_page_match_visible_marks_and_skip_page_controls() {
    let (mut host, mut lent) = (Host::new(), Lent::new());
    host.favorites.clear();
    host.handoff = true;
    host.extra_agents = vec![
        ("opencode", "OpenCode"),
        ("kimi", "Kimi"),
        ("grok", "Grok"),
        ("copilot", "GitHub Copilot"),
        ("antigravity", "Antigravity"),
        ("muse", "Muse"),
        ("devin", "Devin"),
    ];
    open(&mut host, &mut lent);

    // Page forward onto the second rail page (where the `^` previous-page
    // chevron sits above the first mark on page 2).
    press(&mut host, &mut lent, elements::RAIL_NEXT_KEY);

    let (geometry, frame, visible) = read(&host, &lent, |picker| {
        let (geometry, _, frame) = picker.frame().expect("open picker frame");
        (geometry, frame, picker.visible_rail())
    });
    assert!(
        visible.len() >= 4,
        "second page should hold the remaining agents: {visible:?}"
    );
    assert!(
        matches!(&visible[0], RailEntry::Agent(id) if id == "copilot"),
        "first entry on page 2 should be GitHub Copilot, got {visible:?}"
    );

    // Hovering each visible mark on page 2 reports that mark's own name and rect.
    for (entry, expected) in [
        (&visible[0], "GitHub Copilot"),
        (&visible[1], "Antigravity"),
        (&visible[2], "Muse"),
        (&visible[3], "Devin"),
    ] {
        let rect = frame
            .node(elements::mark_key(entry))
            .expect("visible rail mark in frame")
            .rect;
        let tip = read(&host, &lent, |picker| {
            picker.tooltip_at(&geometry, rect.x + rect.w * 0.5, rect.y + rect.h * 0.5)
        })
        .expect("rail mark tooltip");
        assert_eq!(tip.label, expected);
        assert_eq!(tip.anchor, rect);
    }

    // Hovering the previous-page chevron or the `+` manage button does not
    // misreport an agent tooltip from page 1.
    for control in [elements::RAIL_PREVIOUS_KEY, elements::MANAGE_KEY] {
        let rect = frame.node(control).expect("rail control in frame").rect;
        let tip = read(&host, &lent, |picker| {
            picker.tooltip_at(&geometry, rect.x + rect.w * 0.5, rect.y + rect.h * 0.5)
        });
        assert!(
            tip.is_none(),
            "rail control {control:?} must not show an agent tooltip, got {tip:?}"
        );
    }
}
