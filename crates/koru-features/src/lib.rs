// SPDX-License-Identifier: MPL-2.0

//! **Which product surfaces this build shows.**
//!
//! Koru shows documents, files and terminal/shell sessions. Cloud sync, agent
//! sessions, Tasks and Koru AI are on by default; agent views, reminders,
//! canvases and Socials are hidden until switched on. Each flag can be overridden:
//!
//! | Flag | Env var | Hides |
//! | --- | --- | --- |
//! | [`ENABLE_CLOUD_SYNC`] | `KORU_ENABLE_CLOUD_SYNC` | Koru Cloud: sign-in, OAuth, the Cloud page, subscribe pointers |
//! | [`ENABLE_AGENTS`] | `KORU_ENABLE_AGENTS` | agent sessions as tabs (shell sessions stay); **on unless set off** |
//! | [`ENABLE_AGENT_VIEWS`] | `KORU_ENABLE_AGENT_VIEWS` | Explore's Agents and Artifacts views (need agents on as well), and re-runs ([`delegate`]) |
//! | [`ENABLE_CODE`] | `KORU_ENABLE_CODE` | Koru Code (projects, Git worktrees, worktree sessions, files pane; needs agents); **on on nightly/internal, off on stable/beta** |
//! | [`ENABLE_TASKS`] | `KORU_ENABLE_TASKS` | the Tasks view and its entry points (`/due` stays) |
//! | [`ENABLE_AI`] | `KORU_ENABLE_AI` | Koru AI chat and run history (including re-runs with agent views on) |
//! | [`ENABLE_REMINDERS`] | `KORU_ENABLE_REMINDERS` | the reminders UI (the worker still runs) |
//! | [`ENABLE_CANVAS`] | `KORU_ENABLE_CANVAS` | canvases: the Canvases view and canvas tabs |
//! | [`ENABLE_SOCIALS`] | `KORU_ENABLE_SOCIALS` | Socials, and the Agent's Socials publisher |
//! | [`ENABLE_MINI_APPS`] | `KORU_ENABLE_MINI_APPS` | mini-apps: chat mini-app offers, native mini-app tabs, saved mini-app artifacts, rail pins, and mini-app AI/MCP tools |
//!
//! `guide/contributing/FEATURE-FLAGS.md` is the per-surface list.
//!
//! ## Baked in, with an environment override
//!
//! A flag's default is decided when *this crate* is compiled, from
//! `option_env!` on each `KORU_ENABLE_*` name: Cloud sync, agents, Tasks and
//! Koru AI are **on** when unset; the other four flags are **off**. The release
//! tool forwards each of the eight that is set, as `1` or `0`, to
//! `cargo build` (`koru-release::package::run_cargo`), so a release bakes a
//! surface on or off by setting it in its environment or in
//! `.env.production`.
//!
//! At run time a variable that is **set** wins over the baked default in both
//! directions — `KORU_ENABLE_AI=1` shows Koru AI in a build that baked it off,
//! `KORU_ENABLE_AI=0` hides it in one that baked it on — and the answer is
//! latched for the life of the process ([`features`]). The truthiness rule is
//! `koru_env::switch_value`'s, replicated here so this crate stays a leaf (a
//! test holds the two together).
//!
//! **Every read is in this crate.** `option_env!` is evaluated per compiled
//! crate; a second crate baking one of these names with `option_env!` could be
//! compiled under a different environment and disagree.
//!
//! ## UI only
//!
//! A flag hides what a person sees and reaches — menus, shortcuts, tabs,
//! session restore, the accessibility tree. Background workers start exactly
//! as they do with the flag on — with one exception: Koru Agent starts the
//! Socials publisher only while [`socials`] is on, because nothing should
//! publish from a build that hides Socials (ADR-450's 2026-10-10 amendment).
//! Nothing here is a security boundary.
//!
//! ## Tests
//!
//! Under the `testing` feature (turned on by dependents' `[dev-dependencies]`)
//! and in this crate's own tests, the default is [`Features::ALL_ON`] and the
//! environment is ignored, so suites written before the flags keep exercising
//! every surface. A test that means the simplified product says so with
//! [`testing::with`], which overrides the answer on the calling thread only.

use std::sync::OnceLock;

/// The ten surfaces, as one value.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct Features {
    /// Koru Cloud: account sign-in (email, Google, Apple), the Cloud page,
    /// "Subscribe to Koru Cloud", the Cloud sync column section.
    pub cloud_sync: bool,
    /// Agent sessions as tabs: the `+` menu's *Agents ▸*, agent tabs and
    /// their restore, the tray's Agents submenu. Shell sessions are not an
    /// agent.
    pub agents: bool,
    /// Explore's Agents and Artifacts views (their rail slots), and every
    /// way into them: revealing a run or a schedule, opening a result from
    /// the Artifacts column. Shown only with [`Self::agents`] on as well —
    /// see [`agent_views`]. With [`Self::ai`] on too, re-runs are available.
    pub agent_views: bool,
    /// Koru Code: the Code rail view, projects, Git worktrees, worktree
    /// sessions, worktree headers, and the Code files pane. Shown only with
    /// [`Self::agents`] on as well — see [`code`]. On by default on nightly
    /// and local internal/dev builds; hidden on stable and beta.
    pub code: bool,
    /// The Tasks view and every way into it.
    pub tasks: bool,
    /// Koru AI chat, run history and schedules. Re-runs also require [`Self::agent_views`].
    pub ai: bool,
    /// The reminders UI.
    pub reminders: bool,
    /// Canvases: the Canvases view, canvas tabs and every way into them.
    pub canvas: bool,
    /// Socials: the Socials view, its tab and every way into it — and the
    /// Agent's publishing worker, which starts only while this is on.
    pub socials: bool,
    /// Mini-apps: offering mini-app tools in chat, opening or refining native
    /// mini-app tabs, reopening saved mini-app artifacts, rail pins, and
    /// exposing mini-app tools in the AI and MCP servers.
    pub mini_apps: bool,
}

impl Features {
    pub const ALL_ON: Features = Features {
        cloud_sync: true,
        agents: true,
        agent_views: true,
        code: true,
        tasks: true,
        ai: true,
        reminders: true,
        canvas: true,
        socials: true,
        mini_apps: true,
    };
    /// The simplified product: documents, files and shell sessions.
    pub const ALL_OFF: Features = Features {
        cloud_sync: false,
        agents: false,
        agent_views: false,
        code: false,
        tasks: false,
        ai: false,
        reminders: false,
        canvas: false,
        socials: false,
        mini_apps: false,
    };
    /// What this build baked in, before any run-time override.
    pub const BAKED: Features = Features {
        cloud_sync: ENABLE_CLOUD_SYNC,
        agents: ENABLE_AGENTS,
        agent_views: ENABLE_AGENT_VIEWS,
        code: ENABLE_CODE,
        tasks: ENABLE_TASKS,
        ai: ENABLE_AI,
        reminders: ENABLE_REMINDERS,
        canvas: ENABLE_CANVAS,
        socials: ENABLE_SOCIALS,
        mini_apps: ENABLE_MINI_APPS,
    };

    /// The baked defaults with each variable `lookup` reports as set taking
    /// over. Pure, so the rule is testable without touching the process
    /// environment.
    pub fn resolve(baked: Features, lookup: impl Fn(&str) -> Option<String>) -> Features {
        let flag = |name: &str, baked: bool| match lookup(name) {
            Some(value) => switch_value(Some(&value)),
            None => baked,
        };
        Features {
            cloud_sync: flag(env::KORU_ENABLE_CLOUD_SYNC, baked.cloud_sync),
            agents: flag(env::KORU_ENABLE_AGENTS, baked.agents),
            agent_views: flag(env::KORU_ENABLE_AGENT_VIEWS, baked.agent_views),
            code: flag(env::KORU_ENABLE_CODE, baked.code),
            tasks: flag(env::KORU_ENABLE_TASKS, baked.tasks),
            ai: flag(env::KORU_ENABLE_AI, baked.ai),
            reminders: flag(env::KORU_ENABLE_REMINDERS, baked.reminders),
            canvas: flag(env::KORU_ENABLE_CANVAS, baked.canvas),
            socials: flag(env::KORU_ENABLE_SOCIALS, baked.socials),
            mini_apps: flag(env::KORU_ENABLE_MINI_APPS, baked.mini_apps),
        }
    }
}

/// One line for a diagnostic: `cloud_sync=off agents=on ...`. Names only, so
/// it is safe in any log.
impl std::fmt::Display for Features {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let word = |on: bool| if on { "on" } else { "off" };
        write!(
            f,
            "cloud_sync={} agents={} agent_views={} code={} tasks={} ai={} reminders={} canvas={} socials={} mini_apps={}",
            word(self.cloud_sync),
            word(self.agents),
            word(self.agent_views),
            word(self.code),
            word(self.tasks),
            word(self.ai),
            word(self.reminders),
            word(self.canvas),
            word(self.socials),
            word(self.mini_apps)
        )
    }
}

/// The variable names. The registry row for each is in `koru-env`'s `VARS`.
pub mod env {
    pub const KORU_ENABLE_CLOUD_SYNC: &str = "KORU_ENABLE_CLOUD_SYNC";
    pub const KORU_ENABLE_AGENTS: &str = "KORU_ENABLE_AGENTS";
    pub const KORU_ENABLE_AGENT_VIEWS: &str = "KORU_ENABLE_AGENT_VIEWS";
    pub const KORU_ENABLE_CODE: &str = "KORU_ENABLE_CODE";
    pub const KORU_ENABLE_TASKS: &str = "KORU_ENABLE_TASKS";
    pub const KORU_ENABLE_AI: &str = "KORU_ENABLE_AI";
    pub const KORU_ENABLE_REMINDERS: &str = "KORU_ENABLE_REMINDERS";
    pub const KORU_ENABLE_CANVAS: &str = "KORU_ENABLE_CANVAS";
    pub const KORU_ENABLE_SOCIALS: &str = "KORU_ENABLE_SOCIALS";
    pub const KORU_ENABLE_MINI_APPS: &str = "KORU_ENABLE_MINI_APPS";
    /// All ten, in [`super::Features`] field order — what the release tool
    /// forwards to `cargo build`.
    pub const ALL: [&str; 10] = [
        KORU_ENABLE_CLOUD_SYNC,
        KORU_ENABLE_AGENTS,
        KORU_ENABLE_AGENT_VIEWS,
        KORU_ENABLE_CODE,
        KORU_ENABLE_TASKS,
        KORU_ENABLE_AI,
        KORU_ENABLE_REMINDERS,
        KORU_ENABLE_CANVAS,
        KORU_ENABLE_SOCIALS,
        KORU_ENABLE_MINI_APPS,
    ];
}

/// Koru Cloud / OAuth sign-in, as baked into this build. **On when unset**;
/// `KORU_ENABLE_CLOUD_SYNC=0` bakes it off.
pub const ENABLE_CLOUD_SYNC: bool = switch_value_or(option_env!("KORU_ENABLE_CLOUD_SYNC"), true);
/// Agent sessions and artifacts, as baked into this build. **On when unset**
/// (ADR-450's 2026-10-15 amendment); `KORU_ENABLE_AGENTS=0` bakes it off.
pub const ENABLE_AGENTS: bool = switch_value_or(option_env!("KORU_ENABLE_AGENTS"), true);
/// Explore's Agents and Artifacts views, as baked into this build. **Off when
/// unset**: hidden again after the A2UI merge (maintainers, 2026-11-20), as
/// they were before the 2026-11-15 request turned them on.
/// `KORU_ENABLE_AGENT_VIEWS=1` shows them. Re-runs and the
/// "Delete project" menu item follow it too.
pub const ENABLE_AGENT_VIEWS: bool = switch_value(option_env!("KORU_ENABLE_AGENT_VIEWS"));
/// Koru Code (projects, Git worktrees, worktree sessions, files pane), as
/// baked into this build. **On on nightly and local internal/dev builds, off
/// on stable and beta** when unset; `KORU_ENABLE_CODE=1|0` overrides the
/// channel default at compile time or run time.
pub const ENABLE_CODE: bool = switch_value_or(
    option_env!("KORU_ENABLE_CODE"),
    channel_enables_code(option_env!("KORU_RELEASE_CHANNEL")),
);
/// The Tasks view and its entry points, as baked into this build. **On when
/// unset** (the review's note, 2026-10-26, QUESTIONS.md E52): the view ships;
/// `KORU_ENABLE_TASKS=0` bakes it off.
pub const ENABLE_TASKS: bool = switch_value_or(option_env!("KORU_ENABLE_TASKS"), true);
/// Koru AI chat and run history are on when unset. Re-runs also need [`ENABLE_AGENT_VIEWS`].
pub const ENABLE_AI: bool = switch_value_or(option_env!("KORU_ENABLE_AI"), true);
/// The reminders UI, as baked into this build.
pub const ENABLE_REMINDERS: bool = switch_value(option_env!("KORU_ENABLE_REMINDERS"));
/// Canvases, as baked into this build.
pub const ENABLE_CANVAS: bool = switch_value(option_env!("KORU_ENABLE_CANVAS"));
/// Socials authoring, as baked into this build.
pub const ENABLE_SOCIALS: bool = switch_value(option_env!("KORU_ENABLE_SOCIALS"));
/// Mini-apps, as baked into this build. **Off when unset**;
/// `KORU_ENABLE_MINI_APPS=1` turns them on.
pub const ENABLE_MINI_APPS: bool = switch_value(option_env!("KORU_ENABLE_MINI_APPS"));

/// **What this process shows.** Latched on first call: a surface does not
/// appear or vanish mid-session.
pub fn features() -> &'static Features {
    #[cfg(any(test, feature = "testing"))]
    if let Some(features) = testing::current() {
        return features;
    }
    static LATCHED: OnceLock<Features> = OnceLock::new();
    LATCHED.get_or_init(process_features)
}

#[cfg(not(any(test, feature = "testing")))]
fn process_features() -> Features {
    Features::resolve(Features::BAKED, |name| std::env::var(name).ok())
}

/// A test build shows everything and ignores the shell — see the crate docs.
#[cfg(any(test, feature = "testing"))]
fn process_features() -> Features {
    Features::ALL_ON
}

/// Koru Cloud / OAuth sign-in is shown.
pub fn cloud_sync() -> bool {
    features().cloud_sync
}
/// Agent sessions are shown as tabs.
pub fn agents() -> bool {
    features().agents
}
/// Explore's Agents and Artifacts views are shown. They are views *of* agent
/// sessions, so they need agents on as well: setting this alone shows nothing.
pub fn agent_views() -> bool {
    let features = features();
    features.agents && features.agent_views
}
/// Koru Code (the Code rail view, projects, Git worktrees, worktree sessions,
/// worktree headers, and the Code files pane) is shown. Needs agents on as
/// well; defaults on in nightly and local dev builds, off in stable and beta.
pub fn code() -> bool {
    let features = features();
    features.agents && features.code
}
/// The Tasks view and its entry points are shown.
pub fn tasks() -> bool {
    features().tasks
}
/// Koru AI chat, run history and schedules are shown.
pub fn ai() -> bool {
    features().ai
}
/// Re-running a historical run requires both Koru AI and the agent views.
pub fn delegate() -> bool {
    ai() && agent_views()
}
/// **Bots are shown** — the Bots view, a Bot's tab and its conversations.
/// Bots are about agent runtimes, so they follow [`agents`] alone: not the
/// Koru AI switch, and not the Agent-views preference (QUESTIONS O32, the
/// owner's answer).
pub fn bots() -> bool {
    agents()
}
/// **A link to a chat is delivered** — a `koru://chat/…` from another app,
/// an overlay hit, a chat handed to a window of its own profile — when it
/// can open anything: a Koru AI chat ([`ai`]) or a Bot's conversation
/// ([`bots`]). Which one it is only the window can tell, by the chat's Bot
/// label: it opens a Bot's conversation as its Bot's tab and drops an
/// ordinary chat while Koru AI is off.
pub fn chat_links() -> bool {
    ai() || bots()
}
/// The reminders UI is shown.
pub fn reminders() -> bool {
    features().reminders
}
/// Canvases are shown.
pub fn canvas() -> bool {
    features().canvas
}
/// Socials authoring is shown.
pub fn socials() -> bool {
    features().socials
}
/// Mini-apps (chat offers, native tabs, saved mini-app opening, rail pins,
/// and AI/MCP mini-app tools) are enabled.
pub fn mini_apps() -> bool {
    features().mini_apps
}

// ------------------------------------------------------- hidden for now
//
// **Not flags: switches in the source.** A flag above is a surface a release
// may bake on and a person may turn on with a variable. What follows is a
// part of a shown surface that is hidden *for now* — nothing about it is
// configurable, it is one constant to flip back, and it is here, beside the
// flags, so "what does this build hide" has one place to look. The code
// behind each stays built and tested where it can be; turning the constant
// to `true` puts every way into it back.

/// **Home** — the house at the top of the left rail, its page (Inbox, Today,
/// Upcoming, Recent) and its `Alt+H`. Hidden (the user, 2026-11-03): "we
/// don't have anything functional for now". With it off the rail starts at
/// Documents, `Alt+H` does nothing and is taught nowhere, a window that last
/// showed Home reopens on Documents, and nothing opens the Home tab. Home
/// takes no rail slot, so `Alt+1` is the first view drawn.
pub const HOME_SHOWN: bool = false;

/// **The composer's private-chat button** — the detective mask at the left
/// of the Koru AI composer's footer, which makes the chat being written
/// private, or public again. Hidden (the user, 2026-11-03): no chat is made
/// private from the composer. It has no shortcut. A chat that is already
/// private stays private, works as before and still wears its mark in the
/// Chats list; the footer's other controls start where the mask did.
pub const PRIVATE_CHAT_BUTTON_SHOWN: bool = false;

/// **The context column's Tasks section** — the checklist tab at the top of
/// the column beside a document, which lists the tasks in that document.
/// Hidden (the user, 2026-11-03): "Remove tasks from the page context." The
/// Tasks *view* is untouched — its rail square, its page and its chord stay,
/// under the `tasks` flag. With this off the column opens on History, draws no
/// tab strip while History is its only section, and `Ctrl+Alt+J` steps past
/// Tasks; nothing has a shortcut of its own to open it.
pub const CONTEXT_TASKS_SHOWN: bool = false;

/// Whether Home is shown ([`HOME_SHOWN`]).
pub fn home() -> bool {
    HOME_SHOWN
}

/// Whether the composer offers its private-chat button
/// ([`PRIVATE_CHAT_BUTTON_SHOWN`]).
pub fn private_chat_button() -> bool {
    PRIVATE_CHAT_BUTTON_SHOWN
}

/// Whether the context column offers its Tasks section
/// ([`CONTEXT_TASKS_SHOWN`]). Asked beside [`tasks`]: the section needs both.
pub fn context_tasks() -> bool {
    CONTEXT_TASKS_SHOWN
}

/// `koru_env::switch_value`, as a `const fn` so a baked value is a constant:
/// on when set to anything except `""`, `0`, `false`, `no`, `off` (trimmed,
/// case-insensitive); unset is off.
pub const fn switch_value(value: Option<&str>) -> bool {
    let Some(value) = value else {
        return false;
    };
    let bytes = value.as_bytes();
    let mut start = 0;
    let mut end = bytes.len();
    while start < end && bytes[start].is_ascii_whitespace() {
        start += 1;
    }
    while end > start && bytes[end - 1].is_ascii_whitespace() {
        end -= 1;
    }
    let len = end - start;
    !(len == 0
        || eq_ignore_case(bytes, start, len, b"0")
        || eq_ignore_case(bytes, start, len, b"false")
        || eq_ignore_case(bytes, start, len, b"no")
        || eq_ignore_case(bytes, start, len, b"off"))
}

/// Whether the build channel enables Koru Code when `KORU_ENABLE_CODE` is
/// unset. Nightly and local internal/dev builds show Code; stable and beta
/// hide it.
pub const fn channel_enables_code(channel: Option<&str>) -> bool {
    let Some(channel) = channel else {
        return true;
    };
    let bytes = channel.as_bytes();
    let mut start = 0;
    let mut end = bytes.len();
    while start < end && bytes[start].is_ascii_whitespace() {
        start += 1;
    }
    while end > start && bytes[end - 1].is_ascii_whitespace() {
        end -= 1;
    }
    let len = end - start;
    eq_ignore_case(bytes, start, len, b"nightly")
        || eq_ignore_case(bytes, start, len, b"internal")
        || eq_ignore_case(bytes, start, len, b"dev")
}

/// [`switch_value`] with the answer for an unset variable chosen by the
/// caller: a set value follows the truthiness rule, unset is `unset`.
pub const fn switch_value_or(value: Option<&str>, unset: bool) -> bool {
    match value {
        Some(_) => switch_value(value),
        None => unset,
    }
}

const fn eq_ignore_case(bytes: &[u8], start: usize, len: usize, word: &[u8]) -> bool {
    if len != word.len() {
        return false;
    }
    let mut i = 0;
    while i < len {
        if bytes[start + i].to_ascii_lowercase() != word[i] {
            return false;
        }
        i += 1;
    }
    true
}

/// Test-only overrides, on the calling thread.
#[cfg(any(test, feature = "testing"))]
pub mod testing {
    use super::Features;
    use std::cell::Cell;

    thread_local! {
        static OVERRIDE: Cell<Option<&'static Features>> = const { Cell::new(None) };
    }

    pub(crate) fn current() -> Option<&'static Features> {
        OVERRIDE.with(Cell::get)
    }

    /// Restores the previous override when dropped.
    #[must_use = "the override ends when the guard is dropped"]
    pub struct Guard {
        previous: Option<&'static Features>,
    }

    impl Drop for Guard {
        fn drop(&mut self) {
            OVERRIDE.with(|cell| cell.set(self.previous));
        }
    }

    /// Answer `features` on this thread until the guard drops. Leaks one
    /// small value per call, which a test can afford.
    pub fn set(features: Features) -> Guard {
        let leaked: &'static Features = Box::leak(Box::new(features));
        let previous = OVERRIDE.with(|cell| cell.replace(Some(leaked)));
        Guard { previous }
    }

    /// Run `body` with `features` answered on this thread.
    pub fn with<R>(features: Features, body: impl FnOnce() -> R) -> R {
        let _guard = set(features);
        body()
    }
}

#[cfg(test)]
mod tests;
