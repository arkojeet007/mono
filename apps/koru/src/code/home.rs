// SPDX-License-Identifier: MPL-2.0

//! **Open project**, **New worktree** and **New session**: the one tab
//! ([`TabView::CodeHome`](crate::mainview)) that Projects starts things from.
//!
//! - **Open project** is a centred invitation with one primary button, *Open
//!   a folder*. The shell opens the folder that is chosen as a project; there
//!   is no form between the two.
//! - **New worktree** asks for a name, shows where the worktree will be made,
//!   and asks which agent starts in it, in *Chat* or *Terminal*.
//! - **New session** asks only for the agent and where it starts.
//!
//! Once *Create worktree* is pressed the form gives way to **the list of
//! what Koru is doing**: the name checked, the base fetched, the files
//! checked out, the worktree saved. The steps are the host's own
//! ([`WorktreeCreateProgress`]); a failure stops on its step with Git's words
//! under it, and offers the form back or the same request again.
//!
//! **Every control is the library's**: `TextInput` as a form's field,
//! `Dropdown`, `Segmented` and the standard buttons, in one column on one set
//! of gaps. The two forms are the same rows, so they cannot drift apart.

use std::path::PathBuf;
use std::time::Instant;

use koru_core::schema::WorkspaceDoc;
use koru_draw::geometry::Rect;
use koru_draw::text::TextEngine;
use koru_draw::{icons, inspect, scene, theme};
use koru_git::is_valid_worktree_name;
use koru_i18n::code::{Key as Word, t as code_t};
use koru_session_protocol::{ProjectId, WorktreeCreateProgress, WorktreeCreateStep};
use koru_ui::button::{self, ButtonRole, draw_button_enabled};
use koru_ui::dropdown::Dropdown;
use koru_ui::progress_bar::{ProgressBar, ProgressMode};
use koru_ui::segmented::Segmented;
use koru_ui::text_input::{InputStyle, TextInput};
use koru_workspace::Workspace;
use koru_workspace_host::View;
use koru_workspace_host::app::Wake;
use vello::Scene;
use vello::kurbo::Affine;
use winit::event::MouseScrollDelta;
use winit::keyboard::{Key, ModifiersState, NamedKey};
use winit::window::CursorIcon;

use crate::code::agent_option::AgentOption;
use crate::code::agent_picker::{AgentModelChoice, AgentModelPopover, draw_agent_mark};

// ---------------------------------------------------------------- Layout

/// The form's column, and the most the invitation's sentence is set in.
const COL_W: f32 = 600.0;
const SIDE_MARGIN: f32 = 24.0;
const START_ICON_SIZE: f32 = 44.0;
const START_INTRO_GAP: f32 = 12.0;
const START_DESC_GAP: f32 = 8.0;
const START_DESC_MAX_W: f32 = 440.0;
const START_SECTION_GAP: f32 = 24.0;

/// Between one field and the next.
const GROUP_GAP: f32 = 20.0;
/// A field's label to its control.
const LABEL_GAP: f32 = 6.0;
/// A control to the sentence under it.
const HINT_GAP: f32 = 6.0;
/// Two fields side by side.
const PAIR_GAP: f32 = 16.0;
/// The last field to the buttons.
const ACTIONS_GAP: f32 = 24.0;
/// A glyph to the words beside it.
const ICON_GAP: f32 = 8.0;
/// The name field: a button's height, as every form's field is.
const FIELD_H: f32 = button::H;
const TITLE_ICON: f32 = 20.0;
const ROW_ICON: f32 = 14.0;
/// A step's mark, and the ring a step not reached yet shows in its place.
const STEP_ICON: f32 = 16.0;
const STEP_RING_R: f32 = 5.5;
/// A step's line: a button's height, so the list reads on the form's grid.
const STEP_H: f32 = button::H;
/// The bar under the step that is running.
const STEP_BAR_H: f32 = 4.0;
/// How long a creation runs before the page says for how long.
const ELAPSED_AFTER_SECS: u64 = 3;

fn word(key: Word) -> &'static str {
    code_t(crate::format::lang(), key)
}

// ---------------------------------------------------------------- Public types

/// Which page the tab shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CodeHomeStep {
    Start,
    NewWorktree,
    NewSession,
}

/// Context for the **New worktree** page opened from a project row's `+`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewWorktreeContext {
    pub project_id: ProjectId,
    pub project_name: String,
    pub project_root: PathBuf,
    pub base: String,
    /// Parent directory where `<parent>/<worktree_name>` is created.
    /// Defaults to `<project_root>/.wt`.
    pub parent_folder: PathBuf,
    /// Whether the user picked a custom location via *Change folder*.
    pub custom_folder: bool,
}

/// Context for the **New session** page opened from a worktree's `+ New session`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewSessionContext {
    pub project_id: ProjectId,
    pub project_name: String,
    pub worktree_path: PathBuf,
    pub worktree_name: String,
}

/// Which surface opens first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StartSurface {
    Chat,
    Terminal,
}

impl StartSurface {
    const ALL: [Self; 2] = [Self::Chat, Self::Terminal];

    fn index(self) -> usize {
        match self {
            Self::Chat => 0,
            Self::Terminal => 1,
        }
    }
}

/// Action emitted by [`CodeHomeView`] and drained by `MainView`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CodeHomeAction {
    /// Ask for a folder and open it as a project.
    OpenFolder,
    /// Ask for the folder a new worktree is made in, starting from `start`.
    ChangeWorktreeFolder { start: Option<PathBuf> },
    /// Create a new Git worktree inside an existing project and launch its initial surface.
    CreateWorktree {
        project_id: ProjectId,
        name: String,
        base: String,
        /// Custom parent directory if changed from the default `.wt` under root.
        folder: Option<PathBuf>,
        agent: Option<AgentOption>,
        start_in: StartSurface,
    },
    /// Start a new session (Chat or Terminal) inside an existing worktree.
    StartSession {
        project_id: ProjectId,
        worktree_path: PathBuf,
        worktree_name: String,
        agent: Option<AgentOption>,
        start_in: StartSurface,
    },
    /// Open Settings → Agent providers from the Agent & Model picker.
    OpenAgentSettings,
    /// The form was cancelled.
    Cancel,
}

/// Where the keyboard is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Focus {
    OpenFolder,
    Name,
    ChangeFolder,
    Agent,
    StartIn,
    Submit,
    Cancel,
    /// *Back to form*, under a creation that failed.
    Back,
    /// *Retry*, under a creation that failed.
    Retry,
}

/// How far along one line of the creation's list is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StepState {
    Waiting,
    Running,
    Done,
    Failed,
}

/// One line of the creation's list, ready to draw.
#[derive(Clone, Debug, PartialEq)]
pub struct StepRow {
    pub state: StepState,
    pub label: String,
    /// Quiet words at the line's right end: the setup command.
    pub aside: Option<String>,
    /// The bar under a running step, when the step has one.
    pub bar: Option<ProgressMode>,
    /// Quiet words under the line: the file count, a fetch that fell back.
    pub note: Option<String>,
    /// Why the step failed, in Git's own words.
    pub error: Option<String>,
}

/// A creation under way or just failed, shown in place of the form.
struct Creating {
    /// What was asked for, kept so *Retry* asks for exactly it again.
    request: CodeHomeAction,
    name: String,
    folder: String,
    /// The agent that starts afterwards, as the form named it.
    agent: Option<String>,
    started: Instant,
    /// When it failed: the clock stops there.
    ended: Option<Instant>,
    /// The host's last word. `None` until it has said anything, and for a
    /// host too old to say.
    progress: Option<WorktreeCreateProgress>,
    failed: Option<String>,
    bar: ProgressBar,
}

impl Creating {
    fn rows(&self) -> Vec<StepRow> {
        let progress = self.progress.as_ref();
        let mut steps: Vec<(Option<WorktreeCreateStep>, String)> = vec![(
            Some(WorktreeCreateStep::CheckName),
            word(Word::StepCheckName).to_owned(),
        )];
        if let Some(remote_ref) = progress.and_then(|p| p.fetch_ref.as_deref()) {
            steps.push((
                Some(WorktreeCreateStep::Fetch),
                word(Word::StepFetch).replace("{ref}", remote_ref),
            ));
        }
        steps.push((
            Some(WorktreeCreateStep::Checkout),
            word(Word::StepCheckout).to_owned(),
        ));
        steps.push((
            Some(WorktreeCreateStep::Save),
            word(Word::StepSave).to_owned(),
        ));
        let setup = progress.and_then(|p| p.setup.clone());
        if setup.is_some() {
            steps.push((
                Some(WorktreeCreateStep::Setup),
                word(Word::StepSetup).to_owned(),
            ));
        }
        if let Some(agent) = &self.agent {
            steps.push((None, word(Word::StepStartAgent).replace("{agent}", agent)));
        }

        let at = progress.and_then(|p| steps.iter().position(|(step, _)| *step == Some(p.step)));
        steps
            .into_iter()
            .enumerate()
            .map(|(index, (step, label))| {
                let state = match at {
                    Some(at) if index < at => StepState::Done,
                    Some(at) if index == at && self.failed.is_some() => StepState::Failed,
                    Some(at) if index == at => StepState::Running,
                    _ => StepState::Waiting,
                };
                let mut row = StepRow {
                    state,
                    label,
                    aside: None,
                    bar: None,
                    note: None,
                    error: None,
                };
                match step {
                    Some(WorktreeCreateStep::Fetch) => {
                        if state == StepState::Running {
                            row.bar = Some(ProgressMode::Indeterminate);
                        }
                        if state == StepState::Done && progress.is_some_and(|p| p.fetch_failed) {
                            row.note = Some(word(Word::FetchUsedLocalCopy).to_owned());
                        }
                    }
                    Some(WorktreeCreateStep::Checkout) if state == StepState::Running => {
                        let counts = progress.and_then(|p| p.files_done.zip(p.files_total));
                        row.bar = Some(match counts {
                            Some((done, total)) if total > 0 => {
                                ProgressMode::Determinate(done.min(total) as f32 / total as f32)
                            }
                            _ => ProgressMode::Indeterminate,
                        });
                        row.note = counts.map(|(done, total)| {
                            word(Word::FilesProgress)
                                .replace("{done}", &done.min(total).to_string())
                                .replace("{total}", &total.to_string())
                        });
                    }
                    Some(WorktreeCreateStep::Setup) => row.aside = setup.clone(),
                    _ => {}
                }
                if state == StepState::Failed {
                    row.bar = None;
                    row.note = None;
                    row.error = self.failed.clone();
                }
                row
            })
            .collect()
    }
}

/// What the pointer is over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Hover {
    OpenFolder,
    Name,
    ChangeFolder,
    Agent,
    StartIn(usize),
    Cancel,
    Submit,
    Back,
    Retry,
}

/// Where the last frame put what can be pressed.
#[derive(Default)]
struct Hits {
    open_folder: Option<Rect>,
    name: Option<Rect>,
    change_folder: Option<Rect>,
    agent: Option<Rect>,
    start_in: Option<Segmented>,
    cancel: Option<Rect>,
    submit: Option<Rect>,
    back: Option<Rect>,
    retry: Option<Rect>,
}

fn over(rect: Option<Rect>, x: f32, y: f32) -> bool {
    rect.is_some_and(|rect| rect.contains(x, y))
}

/// The *Open project* invitation and the two forms.
pub struct CodeHomeView {
    engine: TextEngine,
    viewport: (f32, f32),
    scroll: f32,
    content_height: f32,
    step: CodeHomeStep,
    name_input: TextInput,
    /// Context when `step == CodeHomeStep::NewWorktree`.
    new_worktree: Option<NewWorktreeContext>,
    /// Context when `step == CodeHomeStep::NewSession`.
    new_session: Option<NewSessionContext>,
    agents: Vec<AgentOption>,
    selected_agent: usize,
    selected_model_label: Option<String>,
    agent_picker: AgentModelPopover,
    start_in: StartSurface,
    focus: Focus,
    hover: Option<Hover>,
    hits: Hits,
    error: Option<String>,
    busy: bool,
    /// The creation that has taken the form's place, while there is one.
    creating: Option<Creating>,
    pending_action: Option<CodeHomeAction>,
}

impl CodeHomeView {
    pub fn new(agents: Vec<AgentOption>) -> Self {
        let mut engine = TextEngine::new();
        let name_input = TextInput::new(&mut engine, theme::role::row());
        let selected_agent = agents.iter().position(|a| a.ready).unwrap_or(0);
        Self {
            engine,
            viewport: (0.0, 0.0),
            scroll: 0.0,
            content_height: 0.0,
            step: CodeHomeStep::Start,
            name_input,
            new_worktree: None,
            new_session: None,
            agents,
            selected_agent,
            selected_model_label: None,
            agent_picker: AgentModelPopover::default(),
            start_in: StartSurface::Chat,
            focus: Focus::OpenFolder,
            hover: None,
            hits: Hits::default(),
            error: None,
            busy: false,
            creating: None,
            pending_action: None,
        }
    }

    #[cfg(test)]
    pub fn step(&self) -> CodeHomeStep {
        self.step
    }

    #[cfg(test)]
    pub fn start_open_folder_rect(&self) -> Rect {
        self.hits.open_folder.expect("the invitation was drawn")
    }

    /// Where the last frame put the form's controls: the name field, the
    /// folder button, the agent field, the *Start in* track and the two
    /// buttons, in reading order.
    #[cfg(test)]
    pub fn form_rects(&self) -> FormRects {
        FormRects {
            name: self.hits.name,
            change_folder: self.hits.change_folder,
            agent: self.hits.agent.expect("the form was drawn"),
            start_in: self
                .hits
                .start_in
                .as_ref()
                .map(|track| track.bounds)
                .expect("the form was drawn"),
            cancel: self.hits.cancel.expect("the form was drawn"),
            submit: self.hits.submit.expect("the form was drawn"),
        }
    }

    /// What the tab is called. A creation names its worktree for as long as
    /// it runs, so the tab already says where the agent is about to appear.
    pub fn tab_title(&self) -> String {
        if let Some(creating) = &self.creating {
            let state = word(if creating.failed.is_some() {
                Word::CreateFailedShort
            } else {
                Word::Creating
            });
            return format!("{} · {state}", creating.name);
        }
        word(match self.step {
            CodeHomeStep::Start => Word::OpenProjectTab,
            CodeHomeStep::NewWorktree => Word::NewWorktree,
            CodeHomeStep::NewSession => Word::NewSession,
        })
        .to_owned()
    }

    /// The host's word on how far the creation has got. `None` changes
    /// nothing: a host that has not answered yet, or cannot, says nothing.
    pub fn set_create_progress(&mut self, progress: Option<WorktreeCreateProgress>) -> bool {
        let Some(creating) = self.creating.as_mut() else {
            return false;
        };
        if creating.failed.is_some() || progress.is_none() || creating.progress == progress {
            return false;
        }
        creating.progress = progress;
        true
    }

    /// The creation's list as the last frame would draw it.
    #[cfg(test)]
    pub fn create_rows(&self) -> Option<Vec<StepRow>> {
        self.creating.as_ref().map(Creating::rows)
    }

    #[cfg(test)]
    pub fn failed_rects(&self) -> Option<(Rect, Rect)> {
        self.hits.back.zip(self.hits.retry)
    }

    /// Project targeted when this tab is in `NewWorktree` or `NewSession` mode.
    pub fn target_project_id(&self) -> Option<ProjectId> {
        match self.step {
            CodeHomeStep::NewWorktree => self.new_worktree.as_ref().map(|c| c.project_id),
            CodeHomeStep::NewSession => self.new_session.as_ref().map(|c| c.project_id),
            CodeHomeStep::Start => None,
        }
    }

    /// Enter the **New worktree** page for an existing Git project.
    pub fn enter_new_worktree(&mut self, ctx: NewWorktreeContext, default_agent: Option<&str>) {
        self.step = CodeHomeStep::NewWorktree;
        self.new_worktree = Some(ctx);
        self.new_session = None;
        self.name_input.set_text(&mut self.engine, "");
        self.enter_form(default_agent);
        self.focus = Focus::Name;
    }

    /// Enter the **New session** page for an existing worktree.
    pub fn enter_new_session(&mut self, ctx: NewSessionContext, default_agent: Option<&str>) {
        self.step = CodeHomeStep::NewSession;
        self.new_worktree = None;
        self.new_session = Some(ctx);
        self.enter_form(default_agent);
        self.focus = Focus::Submit;
    }

    fn enter_form(&mut self, default_agent: Option<&str>) {
        self.error = None;
        self.busy = false;
        self.creating = None;
        self.scroll = 0.0;
        self.agent_picker.close();
        if let Some(agent_id) = default_agent
            && let Some(idx) = self.agents.iter().position(|a| a.id == agent_id)
        {
            self.selected_agent = idx;
            self.selected_model_label = None;
        }
    }

    #[cfg(test)]
    pub fn start_in(&self) -> StartSurface {
        self.start_in
    }

    pub fn set_wake(&mut self, wake: Option<winit::event_loop::EventLoopProxy<Wake>>) {
        self.agent_picker.set_wake(wake);
    }

    pub fn set_agents(&mut self, mut agents: Vec<AgentOption>) {
        if agents.is_empty() {
            return;
        }
        // Preserve any model, effort, and fast selection the person already picked.
        let prev_selected_id = self.agents.get(self.selected_agent).map(|a| a.id.clone());
        let prev_choices: std::collections::HashMap<
            String,
            (String, koru_ai_core::ReasoningChoice, Option<bool>),
        > = self
            .agents
            .iter()
            .map(|a| (a.id.clone(), (a.model.clone(), a.reasoning, a.fast)))
            .collect();
        for a in &mut agents {
            if let Some((m, r, f)) = prev_choices.get(&a.id) {
                a.model = m.clone();
                a.reasoning = *r;
                a.fast = *f;
            }
        }
        if self.agents == agents {
            return;
        }
        self.agents = agents;
        self.selected_agent = prev_selected_id
            .as_deref()
            .and_then(|id| self.agents.iter().position(|a| a.id == id))
            .or_else(|| self.agents.iter().position(|a| a.ready))
            .unwrap_or(0);
        self.agent_picker.on_agents_updated(&self.agents);
    }

    /// Back to the invitation (the `+` in Projects while this tab is open,
    /// or a form that ended while it was the window's only tab).
    pub fn reset_to_start(&mut self) {
        self.step = CodeHomeStep::Start;
        self.new_worktree = None;
        self.new_session = None;
        self.scroll = 0.0;
        self.error = None;
        self.busy = false;
        self.creating = None;
        self.agent_picker.close();
        self.focus = Focus::OpenFolder;
    }

    /// The folder chosen for a new worktree's parent.
    pub fn set_worktree_folder(&mut self, folder: PathBuf) {
        self.error = None;
        if let Some(ctx) = self.new_worktree.as_mut() {
            ctx.parent_folder = folder;
            ctx.custom_folder = true;
        }
    }

    /// What went wrong. A creation keeps its list and fails on the step it
    /// had reached; anything else is a line on the form.
    pub fn set_error(&mut self, message: String) {
        self.busy = false;
        if let Some(creating) = self.creating.as_mut() {
            creating.failed = Some(message);
            creating.ended = Some(Instant::now());
            self.focus = Focus::Retry;
            return;
        }
        self.error = Some(message);
    }

    /// The form again, as it was filled in.
    fn back_to_form(&mut self) -> bool {
        self.creating = None;
        self.busy = false;
        self.error = None;
        self.scroll = 0.0;
        self.focus = Focus::Name;
        true
    }

    /// The same request again, from the first step.
    fn retry_create(&mut self) -> bool {
        let Some(creating) = self.creating.as_mut() else {
            return false;
        };
        let now = Instant::now();
        creating.failed = None;
        creating.ended = None;
        creating.progress = None;
        creating.started = now;
        creating.bar = ProgressBar::new(ProgressMode::Indeterminate, now);
        self.pending_action = Some(creating.request.clone());
        self.busy = true;
        true
    }

    pub fn take_action(&mut self) -> Option<CodeHomeAction> {
        self.pending_action.take()
    }

    /// Where the worktree will be made, as it is shown under the name.
    fn worktree_folder_display(&self) -> Option<String> {
        let ctx = self.new_worktree.as_ref()?;
        let name = self.name_input.raw_text().trim();
        if name.is_empty() {
            let mut shown = display_path(&ctx.parent_folder);
            if !shown.ends_with('/') && !shown.ends_with('\\') {
                shown.push(std::path::MAIN_SEPARATOR);
            }
            return Some(shown);
        }
        Some(display_path(&ctx.parent_folder.join(name)))
    }

    fn can_submit(&self) -> bool {
        if self.busy {
            return false;
        }
        match self.step {
            CodeHomeStep::Start => false,
            CodeHomeStep::NewSession => self.new_session.is_some(),
            CodeHomeStep::NewWorktree => {
                self.new_worktree.is_some()
                    && is_valid_worktree_name(self.name_input.raw_text().trim())
            }
        }
    }

    fn try_submit(&mut self) -> bool {
        if self.busy {
            return false;
        }
        let agent = self.agents.get(self.selected_agent).cloned();
        match self.step {
            CodeHomeStep::Start => false,
            CodeHomeStep::NewSession => {
                let Some(ctx) = self.new_session.clone() else {
                    return false;
                };
                self.error = None;
                self.pending_action = Some(CodeHomeAction::StartSession {
                    project_id: ctx.project_id,
                    worktree_path: ctx.worktree_path,
                    worktree_name: ctx.worktree_name,
                    agent,
                    start_in: self.start_in,
                });
                true
            }
            CodeHomeStep::NewWorktree => {
                let name = self.name_input.raw_text().trim().to_owned();
                if !is_valid_worktree_name(&name) {
                    self.error = Some(word(Word::InvalidWorktreeName).to_owned());
                    self.focus = Focus::Name;
                    return true;
                }
                let Some(ctx) = self.new_worktree.clone() else {
                    return false;
                };
                self.error = None;
                self.busy = true;
                self.agent_picker.close();
                let folder = display_path(&ctx.parent_folder.join(&name));
                let agent_label = agent.as_ref().map(|a| a.label.clone());
                let request = CodeHomeAction::CreateWorktree {
                    project_id: ctx.project_id,
                    name: name.clone(),
                    base: ctx.base,
                    folder: ctx.custom_folder.then_some(ctx.parent_folder),
                    agent,
                    start_in: self.start_in,
                };
                let now = Instant::now();
                self.creating = Some(Creating {
                    request: request.clone(),
                    name,
                    folder,
                    agent: agent_label,
                    started: now,
                    ended: None,
                    progress: None,
                    failed: None,
                    bar: ProgressBar::new(ProgressMode::Indeterminate, now),
                });
                self.scroll = 0.0;
                self.pending_action = Some(request);
                true
            }
        }
    }

    fn ask_worktree_folder(&mut self) -> bool {
        let Some(ctx) = self.new_worktree.as_ref() else {
            return false;
        };
        self.pending_action = Some(CodeHomeAction::ChangeWorktreeFolder {
            start: Some(ctx.parent_folder.clone()),
        });
        true
    }

    fn apply_agent_choice(&mut self, choice: AgentModelChoice) {
        if let Some(agent) = self.agents.get_mut(choice.agent_index) {
            self.selected_agent = choice.agent_index;
            agent.model = choice.model_id.clone();
            agent.reasoning = choice.reasoning;
            agent.fast = choice.fast;
            self.selected_model_label = if choice.model_id == koru_ai_core::AGENT_DEFAULT_MODEL
                || choice.model_id == "default"
            {
                None
            } else {
                Some(choice.model_label)
            };
        }
    }

    fn toggle_agent_picker(&mut self) {
        if self.agent_picker.is_open() {
            self.agent_picker.close();
        } else {
            self.agent_picker
                .open_for(&mut self.engine, &self.agents, self.selected_agent);
        }
    }

    fn clamp_scroll(&mut self) {
        let max_scroll = (self.content_height - self.viewport.1).max(0.0);
        self.scroll = self.scroll.clamp(0.0, max_scroll);
    }

    fn hit_at(&self, x: f32, y: f32) -> Option<Hover> {
        if over(self.hits.open_folder, x, y) {
            Some(Hover::OpenFolder)
        } else if over(self.hits.name, x, y) {
            Some(Hover::Name)
        } else if over(self.hits.change_folder, x, y) {
            Some(Hover::ChangeFolder)
        } else if over(self.hits.agent, x, y) {
            Some(Hover::Agent)
        } else if let Some(segment) = self
            .hits
            .start_in
            .as_ref()
            .and_then(|track| track.segment_at(x, y))
        {
            Some(Hover::StartIn(segment))
        } else if over(self.hits.cancel, x, y) {
            Some(Hover::Cancel)
        } else if over(self.hits.submit, x, y) {
            Some(Hover::Submit)
        } else if over(self.hits.back, x, y) {
            Some(Hover::Back)
        } else if over(self.hits.retry, x, y) {
            Some(Hover::Retry)
        } else {
            None
        }
    }

    /// The agent field's value: the agent, then what was chosen for it.
    fn agent_value(&self) -> String {
        let selected = self.agents.get(self.selected_agent);
        let mut parts: Vec<String> = vec![
            selected
                .map(|a| a.label.clone())
                .unwrap_or_else(|| word(Word::NoAgentsAvailable).to_owned()),
        ];
        if let Some(model) = &self.selected_model_label {
            parts.push(model.clone());
        }
        if let Some(agent) = selected {
            if agent.reasoning != koru_ai_core::ReasoningChoice::Default {
                parts.push(crate::code::agent_picker::effort_short_word(
                    crate::format::lang(),
                    agent.reasoning,
                ));
            }
            if agent.fast == Some(true) {
                parts.push(word(Word::FastMode).to_owned());
            }
        }
        parts.join(" · ")
    }

    fn draw_start(&mut self, scene_out: &mut Scene, root: Affine) {
        let p = theme::p();
        let (vw, vh) = self.viewport;

        let mark = self.engine.icon_layout(icons::CUBE, START_ICON_SIZE);
        let heading = self.engine.simple_layout(
            word(Word::OpenProjectTitle),
            theme::role::title().with_weight(theme::FontWeight::Bold),
        );
        let desc_w = START_DESC_MAX_W.min((vw - SIDE_MARGIN * 2.0).max(240.0));
        let desc = self.engine.simple_layout_wrapped_centered(
            word(Word::OpenProjectBody),
            theme::role::ui(),
            desc_w,
        );
        let intro_w = mark.width().max(heading.width()).max(desc_w);
        let intro_h =
            mark.height() + START_INTRO_GAP + heading.height() + START_DESC_GAP + desc.height();

        let open_label = word(Word::OpenFolder);
        let open_w = button::button_width(&mut self.engine, open_label);

        let chooser_w = intro_w.max(open_w);
        let chooser_h = intro_h + START_SECTION_GAP + button::H;
        let chooser_x = (vw - chooser_w) * 0.5;
        let chooser_y = ((vh - chooser_h) * 0.5).max(SIDE_MARGIN) - self.scroll;
        let center_x = vw * 0.5;

        let _chooser = inspect::scope(
            "CodeHomeStart",
            "column",
            root,
            scene::rect(chooser_x, chooser_y, chooser_w, chooser_h),
            |r| {
                r.property("step", "start", "page");
            },
        );

        let heading_y = chooser_y + mark.height() + START_INTRO_GAP;
        let desc_y = heading_y + heading.height() + START_DESC_GAP;
        scene::draw_layout(
            scene_out,
            root,
            &mark,
            center_x - mark.width() * 0.5,
            chooser_y,
            Some(p.accent),
        );
        scene::draw_layout(
            scene_out,
            root,
            &heading,
            center_x - heading.width() * 0.5,
            heading_y,
            Some(p.text),
        );
        scene::draw_layout(
            scene_out,
            root,
            &desc,
            center_x - desc_w * 0.5,
            desc_y,
            Some(p.text_dim),
        );

        let open_rect = Rect::new(
            center_x - open_w * 0.5,
            chooser_y + intro_h + START_SECTION_GAP,
            open_w,
            button::H,
        );
        self.hits.open_folder = Some(open_rect);
        draw_button_enabled(
            scene_out,
            root,
            &mut self.engine,
            open_rect,
            open_label,
            ButtonRole::Primary,
            self.hover == Some(Hover::OpenFolder),
            self.focus == Focus::OpenFolder,
            true,
        );

        self.content_height = chooser_h + SIDE_MARGIN * 2.0;
    }

    /// A glyph and the words beside it on one line of height `h`, the words
    /// cut to the column. Returns nothing: the caller owns the advance.
    #[allow(clippy::too_many_arguments)]
    fn draw_icon_line(
        &mut self,
        scene_out: &mut Scene,
        root: Affine,
        row: Rect,
        glyph: char,
        size: f32,
        text: &str,
        style: theme::TextStyle,
        ink: vello::peniko::Color,
        glyph_ink: vello::peniko::Color,
    ) {
        let icon = self.engine.icon_layout(glyph, size);
        let text_x = row.x + icon.width() + ICON_GAP;
        let shown = self
            .engine
            .elided_middle(text, style, (row.x + row.w - text_x).max(0.0));
        let layout = self.engine.simple_layout(&shown, style);
        scene::draw_layout(
            scene_out,
            root,
            &icon,
            row.x,
            scene::centre_y_in(&icon, row),
            Some(glyph_ink),
        );
        scene::draw_layout(
            scene_out,
            root,
            &layout,
            text_x,
            scene::centre_y_in(&layout, row),
            Some(ink),
        );
    }

    /// A field's label, and the `y` its control starts at.
    fn draw_label(
        &mut self,
        scene_out: &mut Scene,
        root: Affine,
        x: f32,
        y: f32,
        key: Word,
    ) -> f32 {
        let label = self.engine.simple_layout(word(key), theme::role::row());
        scene::draw_layout(scene_out, root, &label, x, y, Some(theme::p().text));
        y + label.height() + LABEL_GAP
    }

    /// The sentence under a control, and the `y` it ends at.
    fn draw_hint(
        &mut self,
        scene_out: &mut Scene,
        root: Affine,
        x: f32,
        y: f32,
        w: f32,
        text: &str,
        ink: vello::peniko::Color,
    ) -> f32 {
        let hint = self
            .engine
            .simple_layout_wrapped(text, theme::role::meta(), w);
        scene::draw_layout(scene_out, root, &hint, x, y + HINT_GAP, Some(ink));
        y + HINT_GAP + hint.height()
    }

    fn draw_form(&mut self, scene_out: &mut Scene, root: Affine, caret_on: bool) {
        let p = theme::p();
        let (vw, vh) = self.viewport;
        let col_w = (vw - SIDE_MARGIN * 2.0).clamp(280.0, COL_W);
        let col_x = ((vw - col_w) * 0.5).max(SIDE_MARGIN);
        let is_worktree = self.step == CodeHomeStep::NewWorktree;
        let top = (vh * 0.12).clamp(SIDE_MARGIN, 96.0);
        let mut y = top - self.scroll;

        let _col = inspect::scope(
            "CodeHomeForm",
            "column",
            root,
            scene::rect(col_x, y, col_w, self.content_height),
            |r| {
                r.property(
                    "step",
                    if is_worktree { "worktree" } else { "session" },
                    "page",
                );
            },
        );

        // Where this is being made: the project, or the project and worktree.
        let place = match self.step {
            CodeHomeStep::NewWorktree => self.new_worktree.as_ref().map(|c| c.project_name.clone()),
            CodeHomeStep::NewSession => self
                .new_session
                .as_ref()
                .map(|c| format!("{} / {}", c.project_name, c.worktree_name)),
            CodeHomeStep::Start => None,
        };
        if let Some(place) = place {
            let line = theme::role::meta().metrics.line_height;
            self.draw_icon_line(
                scene_out,
                root,
                Rect::new(col_x, y, col_w, line),
                icons::FOLDER,
                ROW_ICON,
                &place,
                theme::role::meta(),
                p.text_dim,
                p.text_dim,
            );
            y += line + LABEL_GAP;
        }

        // The page's name, its glyph on the same line.
        let title_style = theme::role::subtitle().with_weight(theme::FontWeight::SemiBold);
        let title_h = title_style.metrics.line_height;
        self.draw_icon_line(
            scene_out,
            root,
            Rect::new(col_x, y, col_w, title_h),
            if is_worktree {
                icons::GIT_BRANCH
            } else {
                icons::TERMINAL
            },
            TITLE_ICON,
            word(if is_worktree {
                Word::NewWorktree
            } else {
                Word::NewSession
            }),
            title_style,
            p.text,
            p.text_dim,
        );
        y += title_h + GROUP_GAP;

        if is_worktree {
            // Name.
            y = self.draw_label(scene_out, root, col_x, y, Word::WorktreeNameLabel);
            let name_rect = Rect::new(col_x, y, col_w, FIELD_H);
            self.hits.name = Some(name_rect);
            let focused = self.focus == Focus::Name;
            self.name_input.draw(
                scene_out,
                root,
                &mut self.engine,
                name_rect,
                InputStyle::form(focused).caret_shown(caret_on),
                Some("fix-login-bug"),
                focused,
            );
            y += FIELD_H + GROUP_GAP;

            // Where it is made: the path, and the button that changes it.
            y = self.draw_label(scene_out, root, col_x, y, Word::WorktreeFolderLabel);
            let change_label =
                koru_i18n::t(crate::format::lang(), koru_i18n::Key::TerminalChangeFolder);
            let change_w = button::button_width(&mut self.engine, change_label);
            let change_rect = Rect::new(col_x + col_w - change_w, y, change_w, button::H);
            self.hits.change_folder = Some(change_rect);
            let path = self.worktree_folder_display().unwrap_or_default();
            self.draw_icon_line(
                scene_out,
                root,
                Rect::new(col_x, y, col_w - change_w - PAIR_GAP, button::H),
                icons::FOLDER,
                ROW_ICON,
                &path,
                theme::role::row(),
                p.text,
                p.text_dim,
            );
            draw_button_enabled(
                scene_out,
                root,
                &mut self.engine,
                change_rect,
                change_label,
                ButtonRole::Secondary,
                self.hover == Some(Hover::ChangeFolder),
                self.focus == Focus::ChangeFolder,
                !self.busy,
            );
            y = self.draw_hint(
                scene_out,
                root,
                col_x,
                y + button::H,
                col_w,
                word(Word::WorktreeFolderHint),
                p.text_dim,
            ) + GROUP_GAP;
        }

        // Agent and Start in: two fields of one height, side by side.
        let half_w = (col_w - PAIR_GAP) * 0.5;
        let right_x = col_x + half_w + PAIR_GAP;
        let controls_y = self.draw_label(scene_out, root, col_x, y, Word::AgentLabel);
        self.draw_label(scene_out, root, right_x, y, Word::StartInLabel);
        y = controls_y;

        let agent_rect = Rect::new(col_x, y, half_w, Dropdown::H);
        self.hits.agent = Some(agent_rect);
        let agent_value = self.agent_value();
        let has_agent = self.agents.get(self.selected_agent).is_some();
        Dropdown::new(&agent_value)
            .open(self.agent_picker.is_open())
            .led(has_agent)
            .enabled(has_agent)
            .draw_focused(
                scene_out,
                root,
                &mut self.engine,
                agent_rect,
                self.hover == Some(Hover::Agent),
                self.focus == Focus::Agent && !self.agent_picker.is_open(),
                1.0,
            );
        if let Some(agent_id) = self.agents.get(self.selected_agent).map(|a| a.id.clone()) {
            draw_agent_mark(
                scene_out,
                root,
                &mut self.engine,
                &agent_id,
                Dropdown::lead_rect(agent_rect),
                p.text,
            );
        }

        let surfaces = [word(Word::StartInChat), word(Word::StartInTerminal)];
        let track = Segmented::layout_in(
            &mut self.engine,
            &surfaces,
            Rect::new(right_x, y, half_w, Segmented::H),
        );
        track.draw_focused(
            scene_out,
            root,
            &mut self.engine,
            &surfaces,
            Some(self.start_in.index()),
            match self.hover {
                Some(Hover::StartIn(segment)) => Some(segment),
                _ => None,
            },
            self.focus == Focus::StartIn,
            1.0,
        );
        self.hits.start_in = Some(track);

        y = self.draw_hint(
            scene_out,
            root,
            col_x,
            y + Dropdown::H.max(Segmented::H),
            col_w,
            word(Word::StartInHint),
            p.text_dim,
        );

        if let Some(error) = self.error.clone() {
            y = self.draw_hint(scene_out, root, col_x, y, col_w, &error, p.notice_fg);
        }

        // Cancel, then the answer that ends the form, from the right.
        y += ACTIONS_GAP;
        let submit_label = word(match (self.busy, is_worktree) {
            (true, true) => Word::Creating,
            (true, false) => Word::Starting,
            (false, true) => Word::CreateWorktree,
            (false, false) => Word::StartSession,
        });
        let cancel_label = word(Word::Cancel);
        let widths = [
            button::button_width(&mut self.engine, cancel_label),
            button::button_width(&mut self.engine, submit_label),
        ];
        let rects = button::row_from_right(col_x + col_w, y, &widths);
        let (cancel_rect, submit_rect) = (rects[0], rects[1]);
        self.hits.cancel = Some(cancel_rect);
        self.hits.submit = Some(submit_rect);
        draw_button_enabled(
            scene_out,
            root,
            &mut self.engine,
            cancel_rect,
            cancel_label,
            ButtonRole::Secondary,
            self.hover == Some(Hover::Cancel),
            self.focus == Focus::Cancel,
            !self.busy,
        );
        let can_submit = self.can_submit();
        draw_button_enabled(
            scene_out,
            root,
            &mut self.engine,
            submit_rect,
            submit_label,
            ButtonRole::Primary,
            self.hover == Some(Hover::Submit),
            self.focus == Focus::Submit,
            can_submit,
        );

        y += button::H;
        self.content_height = y + self.scroll + SIDE_MARGIN;
    }

    /// The creation's page: what is being made, then one line per step.
    fn draw_creating(&mut self, scene_out: &mut Scene, root: Affine) {
        // Taken out for the frame: its rows are drawn with the engine, which
        // is this view's too.
        let Some(mut creating) = self.creating.take() else {
            return;
        };
        let p = theme::p();
        let now = Instant::now();
        let (vw, vh) = self.viewport;
        let col_w = (vw - SIDE_MARGIN * 2.0).clamp(280.0, COL_W);
        let col_x = ((vw - col_w) * 0.5).max(SIDE_MARGIN);
        let top = (vh * 0.12).clamp(SIDE_MARGIN, 96.0);
        let mut y = top - self.scroll;
        let failed = creating.failed.is_some();

        let _col = inspect::scope(
            "CodeHomeCreating",
            "column",
            root,
            scene::rect(col_x, y, col_w, self.content_height),
            |r| {
                r.property("state", if failed { "failed" } else { "running" }, "page");
            },
        );

        // Which project, as the form said it.
        if let Some(project) = self.new_worktree.as_ref().map(|c| c.project_name.clone()) {
            let line = theme::role::meta().metrics.line_height;
            self.draw_icon_line(
                scene_out,
                root,
                Rect::new(col_x, y, col_w, line),
                icons::FOLDER,
                ROW_ICON,
                &project,
                theme::role::meta(),
                p.text_dim,
                p.text_dim,
            );
            y += line + LABEL_GAP;
        }

        // What is being made, and where.
        let title_style = theme::role::subtitle().with_weight(theme::FontWeight::SemiBold);
        let title_h = title_style.metrics.line_height;
        let title = word(if failed {
            Word::CouldNotCreateNamed
        } else {
            Word::CreatingNamed
        })
        .replace("{name}", &creating.name);
        self.draw_icon_line(
            scene_out,
            root,
            Rect::new(col_x, y, col_w, title_h),
            icons::GIT_BRANCH,
            TITLE_ICON,
            &title,
            title_style,
            p.text,
            if failed { p.notice_fg } else { p.text_dim },
        );
        y += title_h + LABEL_GAP;
        let text_x = col_x + TITLE_ICON + ICON_GAP;
        let text_w = (col_x + col_w - text_x).max(0.0);
        let folder = self
            .engine
            .elided_middle(&creating.folder, theme::role::meta(), text_w);
        let folder = self.engine.simple_layout(&folder, theme::role::meta());
        scene::draw_layout(scene_out, root, &folder, text_x, y, Some(p.text_dim));
        y += folder.height() + GROUP_GAP;

        let rows = creating.rows();
        // A host that has not said where it is: the work is still moving.
        let unplaced = !failed && rows.iter().all(|row| row.state == StepState::Waiting);
        if unplaced {
            creating.bar.set_mode(ProgressMode::Indeterminate, now);
            creating.bar.draw(
                scene_out,
                root,
                Rect::new(col_x, y, col_w, STEP_BAR_H),
                now,
                1.0,
            );
            y += STEP_BAR_H + LABEL_GAP;
        }

        let label_x = col_x + STEP_ICON + ICON_GAP;
        let label_w = (col_x + col_w - label_x).max(0.0);
        for row in &rows {
            let line = Rect::new(col_x, y, col_w, STEP_H);
            let _step = inspect::scope(
                "CodeHomeStep",
                "row",
                root,
                scene::rect(line.x, line.y, line.w, line.h),
                |r| {
                    r.property(
                        "state",
                        match row.state {
                            StepState::Waiting => "waiting",
                            StepState::Running => "running",
                            StepState::Done => "done",
                            StepState::Failed => "failed",
                        },
                        "step",
                    );
                },
            );
            // The mark: a ring until the step is reached.
            let mark = match row.state {
                StepState::Waiting => None,
                StepState::Running => Some((icons::CIRCLE_NOTCH, p.accent)),
                StepState::Done => Some((icons::CHECK, p.success)),
                StepState::Failed => Some((icons::WARNING, p.notice_fg)),
            };
            match mark {
                Some((glyph, ink)) => {
                    let icon = self.engine.icon_layout(glyph, STEP_ICON);
                    scene::draw_layout(
                        scene_out,
                        root,
                        &icon,
                        col_x,
                        scene::centre_y_in(&icon, line),
                        Some(ink),
                    );
                }
                None => scene::stroke(
                    scene_out,
                    root,
                    p.text_dim,
                    1.25,
                    &scene::circle(col_x + STEP_ICON * 0.5, line.y + line.h * 0.5, STEP_RING_R),
                ),
            }
            // The quiet words at the right end, then the label in what is left.
            let mut label_room = label_w;
            if let Some(aside) = &row.aside {
                let shown = self
                    .engine
                    .elided_middle(aside, theme::role::meta(), label_w * 0.5);
                let aside = self.engine.simple_layout(&shown, theme::role::meta());
                scene::draw_layout(
                    scene_out,
                    root,
                    &aside,
                    col_x + col_w - aside.width(),
                    scene::centre_y_in(&aside, line),
                    Some(p.text_dim),
                );
                label_room = (label_w - aside.width() - PAIR_GAP).max(0.0);
            }
            let style = if matches!(row.state, StepState::Running | StepState::Failed) {
                theme::role::row().with_weight(theme::FontWeight::Medium)
            } else {
                theme::role::row()
            };
            let shown = self.engine.elided_middle(&row.label, style, label_room);
            let label = self.engine.simple_layout(&shown, style);
            scene::draw_layout(
                scene_out,
                root,
                &label,
                label_x,
                scene::centre_y_in(&label, line),
                Some(if row.state == StepState::Waiting {
                    p.text_dim
                } else {
                    p.text
                }),
            );
            y += STEP_H;

            if let Some(mode) = row.bar {
                creating.bar.set_mode(mode, now);
                creating.bar.draw(
                    scene_out,
                    root,
                    Rect::new(label_x, y, label_w, STEP_BAR_H),
                    now,
                    1.0,
                );
                y += STEP_BAR_H;
            }
            if let Some(note) = &row.note {
                y = self.draw_hint(scene_out, root, label_x, y, label_w, note, p.text_dim);
            }
            if let Some(error) = &row.error {
                y = self.draw_hint(
                    scene_out,
                    root,
                    label_x,
                    y - HINT_GAP,
                    label_w,
                    error,
                    p.notice_fg,
                );
            }
            if row.bar.is_some() || row.note.is_some() || row.error.is_some() {
                y += LABEL_GAP;
            }
        }

        // A failure the host never placed on a step still has to be read.
        if failed
            && rows.iter().all(|row| row.error.is_none())
            && let Some(error) = creating.failed.clone()
        {
            y = self.draw_hint(scene_out, root, col_x, y, col_w, &error, p.notice_fg);
        }

        // How long it has been, and what a failure can be answered with.
        y += ACTIONS_GAP;
        let elapsed = creating
            .ended
            .unwrap_or(now)
            .saturating_duration_since(creating.started)
            .as_secs();
        if elapsed >= ELAPSED_AFTER_SECS {
            let clock = self
                .engine
                .simple_layout(&format!("{elapsed} s"), theme::role::meta());
            scene::draw_layout(
                scene_out,
                root,
                &clock,
                col_x,
                scene::centre_y_in(&clock, Rect::new(col_x, y, col_w, button::H)),
                Some(p.text_dim),
            );
        }
        if failed {
            let back_label = word(Word::BackToForm);
            let retry_label = word(Word::Retry);
            let widths = [
                button::button_width(&mut self.engine, back_label),
                button::button_width(&mut self.engine, retry_label),
            ];
            let rects = button::row_from_right(col_x + col_w, y, &widths);
            let (back_rect, retry_rect) = (rects[0], rects[1]);
            self.hits.back = Some(back_rect);
            self.hits.retry = Some(retry_rect);
            draw_button_enabled(
                scene_out,
                root,
                &mut self.engine,
                back_rect,
                back_label,
                ButtonRole::Secondary,
                self.hover == Some(Hover::Back),
                self.focus == Focus::Back,
                true,
            );
            draw_button_enabled(
                scene_out,
                root,
                &mut self.engine,
                retry_rect,
                retry_label,
                ButtonRole::Primary,
                self.hover == Some(Hover::Retry),
                self.focus == Focus::Retry,
                true,
            );
        }
        y += button::H;
        self.content_height = y + self.scroll + SIDE_MARGIN;
        self.creating = Some(creating);
    }

    /// The form's stops, in reading order.
    fn stops(&self) -> &'static [Focus] {
        match self.step {
            CodeHomeStep::Start => &[Focus::OpenFolder],
            CodeHomeStep::NewWorktree => &[
                Focus::Name,
                Focus::ChangeFolder,
                Focus::Agent,
                Focus::StartIn,
                Focus::Cancel,
                Focus::Submit,
            ],
            CodeHomeStep::NewSession => {
                &[Focus::Agent, Focus::StartIn, Focus::Cancel, Focus::Submit]
            }
        }
    }

    fn cycle_focus(&mut self, reverse: bool) {
        let stops = self.stops();
        let at = stops.iter().position(|f| *f == self.focus).unwrap_or(0);
        let next = if reverse {
            (at + stops.len() - 1) % stops.len()
        } else {
            (at + 1) % stops.len()
        };
        self.focus = stops[next];
    }

    fn open_folder(&mut self) -> bool {
        self.focus = Focus::OpenFolder;
        self.pending_action = Some(CodeHomeAction::OpenFolder);
        true
    }
}

/// Where a drawn form's controls are, for tests of its layout.
#[cfg(test)]
#[derive(Clone, Copy, Debug)]
pub struct FormRects {
    pub name: Option<Rect>,
    pub change_folder: Option<Rect>,
    pub agent: Rect,
    pub start_in: Rect,
    pub cancel: Rect,
    pub submit: Rect,
}

impl View for CodeHomeView {
    fn key(
        &mut self,
        _ws: &mut WorkspaceDoc,
        key: &Key,
        text: Option<&str>,
        mods: ModifiersState,
    ) -> bool {
        if self.busy {
            return true;
        }
        if self.creating.is_some() {
            // Only a creation that failed is still here with the keyboard.
            return match key {
                Key::Named(NamedKey::Escape) => self.back_to_form(),
                Key::Named(NamedKey::Tab | NamedKey::ArrowLeft | NamedKey::ArrowRight) => {
                    self.focus = if self.focus == Focus::Retry {
                        Focus::Back
                    } else {
                        Focus::Retry
                    };
                    true
                }
                Key::Named(NamedKey::Enter | NamedKey::Space) => {
                    if self.focus == Focus::Back {
                        self.back_to_form()
                    } else {
                        self.retry_create()
                    }
                }
                _ => true,
            };
        }
        if self.step == CodeHomeStep::Start {
            return match key {
                Key::Named(NamedKey::Enter | NamedKey::Space) => self.open_folder(),
                _ => false,
            };
        }
        if self.agent_picker.is_open() {
            let (handled, choice) = self.agent_picker.key(
                &mut self.engine,
                &self.agents,
                self.selected_agent,
                key,
                text,
                mods,
            );
            if let Some(picked) = choice {
                self.apply_agent_choice(picked);
            }
            if self.agent_picker.take_open_settings_request() {
                self.pending_action = Some(CodeHomeAction::OpenAgentSettings);
            }
            if handled {
                return true;
            }
        }
        let pressed = matches!(key, Key::Named(NamedKey::Enter | NamedKey::Space));
        match key {
            Key::Named(NamedKey::Escape) => {
                self.pending_action = Some(CodeHomeAction::Cancel);
                return true;
            }
            Key::Named(NamedKey::Enter) if koru_keys::has_primary(mods) => {
                return self.try_submit();
            }
            Key::Named(NamedKey::Tab) => {
                self.cycle_focus(mods.shift_key());
                return true;
            }
            _ => {}
        }
        match self.focus {
            Focus::Name => {
                if matches!(key, Key::Named(NamedKey::Enter)) {
                    return self.try_submit();
                }
                self.name_input.key(&mut self.engine, key, text, mods);
                true
            }
            Focus::ChangeFolder => pressed && self.ask_worktree_folder(),
            Focus::Agent => {
                if pressed || matches!(key, Key::Named(NamedKey::ArrowDown)) {
                    self.toggle_agent_picker();
                    return true;
                }
                false
            }
            Focus::StartIn => match key {
                Key::Named(NamedKey::ArrowLeft) => {
                    self.start_in = StartSurface::Chat;
                    true
                }
                Key::Named(NamedKey::ArrowRight) => {
                    self.start_in = StartSurface::Terminal;
                    true
                }
                _ => false,
            },
            Focus::Submit => pressed && self.try_submit(),
            Focus::Cancel => {
                if pressed {
                    self.pending_action = Some(CodeHomeAction::Cancel);
                }
                pressed
            }
            Focus::OpenFolder | Focus::Back | Focus::Retry => false,
        }
    }

    fn mouse_down(&mut self, _ws: &mut WorkspaceDoc, x: f32, y: f32, _ctrl: bool) -> bool {
        if self.busy {
            return true;
        }
        if self.creating.is_some() {
            return match self.hit_at(x, y) {
                Some(Hover::Back) => self.back_to_form(),
                Some(Hover::Retry) => self.retry_create(),
                _ => true,
            };
        }
        if self.agent_picker.is_open() {
            // Pressing the field again closes its list.
            if over(self.hits.agent, x, y) {
                self.agent_picker.close();
                return true;
            }
            let (consumed, choice) = self.agent_picker.pointer_press(
                &mut self.engine,
                &self.agents,
                self.selected_agent,
                x,
                y,
            );
            if let Some(picked) = choice {
                self.apply_agent_choice(picked);
            }
            if self.agent_picker.take_open_settings_request() {
                self.pending_action = Some(CodeHomeAction::OpenAgentSettings);
            }
            if consumed {
                return true;
            }
        }
        match self.hit_at(x, y) {
            Some(Hover::OpenFolder) => self.open_folder(),
            Some(Hover::Name) => {
                self.focus = Focus::Name;
                if let Some(rect) = self.hits.name {
                    self.name_input.click(&mut self.engine, rect, x, y);
                }
                true
            }
            Some(Hover::ChangeFolder) => {
                self.focus = Focus::ChangeFolder;
                self.ask_worktree_folder()
            }
            Some(Hover::Agent) => {
                self.focus = Focus::Agent;
                if self.agents.get(self.selected_agent).is_some() {
                    self.toggle_agent_picker();
                }
                true
            }
            Some(Hover::StartIn(segment)) => {
                self.focus = Focus::StartIn;
                if let Some(surface) = StartSurface::ALL.get(segment) {
                    self.start_in = *surface;
                }
                true
            }
            Some(Hover::Cancel) => {
                self.pending_action = Some(CodeHomeAction::Cancel);
                true
            }
            Some(Hover::Submit) => self.try_submit(),
            Some(Hover::Back | Hover::Retry) | None => false,
        }
    }

    fn mouse_move(&mut self, x: f32, y: f32) -> bool {
        if self.agent_picker.is_open() {
            let picker_changed = self.agent_picker.pointer_move(
                &mut self.engine,
                &self.agents,
                self.selected_agent,
                x,
                y,
            );
            let next = over(self.hits.agent, x, y).then_some(Hover::Agent);
            let hover_changed = next != self.hover;
            self.hover = next;
            return picker_changed || hover_changed;
        }
        let next = self.hit_at(x, y);
        if next != self.hover {
            self.hover = next;
            true
        } else {
            false
        }
    }

    fn mouse_up(&mut self, _ws: &mut WorkspaceDoc) -> bool {
        self.agent_picker.release_drag();
        false
    }

    fn mouse_double_click(&mut self, _ws: &WorkspaceDoc, _x: f32, _y: f32) -> bool {
        false
    }

    fn scroll_by(&mut self, delta: MouseScrollDelta) {
        if self
            .agent_picker
            .scroll_by(&mut self.engine, &self.agents, self.selected_agent, delta)
        {
            return;
        }
        let dy = match delta {
            MouseScrollDelta::LineDelta(_, y) => -y * 36.0,
            MouseScrollDelta::PixelDelta(p) => -(p.y as f32),
        };
        self.scroll += dy;
        self.clamp_scroll();
    }

    fn set_viewport(&mut self, w: f32, h: f32) {
        self.viewport = (w, h);
        self.clamp_scroll();
    }

    fn cursor_icon(&self) -> CursorIcon {
        if let Some(icon) = self
            .agent_picker
            .cursor_icon(&self.agents, self.selected_agent)
        {
            if self.hover == Some(Hover::Agent) {
                return koru_ui::cursor::PRESS;
            }
            return icon;
        }
        match self.hover {
            Some(Hover::Name) => CursorIcon::Text,
            Some(_) => koru_ui::cursor::PRESS,
            None => CursorIcon::Default,
        }
    }

    fn adopt(&mut self, _ws: &WorkspaceDoc) {}

    fn reseat(&mut self, _ws: &WorkspaceDoc) {}

    fn invalidate(&mut self) {}

    fn maintain(&mut self, _ws: &mut WorkspaceDoc, _now: std::time::Instant) -> bool {
        self.agent_picker.poll()
    }

    fn draw(
        &mut self,
        scene_out: &mut Scene,
        _workspace: &Workspace,
        _images: &koru_draw::ImageCache,
        root: Affine,
        caret_on: bool,
        _pointer: (f32, f32),
    ) {
        let p = theme::p();
        let (vw, vh) = self.viewport;
        scene::fill(scene_out, root, p.bg, &scene::rect(0.0, 0.0, vw, vh));
        self.hits = Hits::default();

        if self.step == CodeHomeStep::Start {
            self.draw_start(scene_out, root);
            return;
        }
        if self.creating.is_some() {
            self.draw_creating(scene_out, root);
            return;
        }
        self.draw_form(scene_out, root, caret_on);
        if self.agent_picker.is_open()
            && let Some(anchor) = self.hits.agent
        {
            let selected_model = self
                .agents
                .get(self.selected_agent)
                .map(|a| a.model.clone())
                .unwrap_or_default();
            self.agent_picker.draw(
                scene_out,
                root,
                &mut self.engine,
                anchor,
                self.viewport,
                &self.agents,
                self.selected_agent,
                &selected_model,
                caret_on,
            );
        }
    }
}

fn display_path(path: &std::path::Path) -> String {
    #[cfg(windows)]
    let home = std::env::var_os("USERPROFILE").map(PathBuf::from);
    #[cfg(not(windows))]
    let home = std::env::var_os("HOME").map(PathBuf::from);
    if let Some(h) = home
        && let Ok(rel) = path.strip_prefix(&h)
    {
        let rel_str = rel.to_string_lossy().replace('\\', "/");
        if rel_str.is_empty() {
            return "~".to_owned();
        }
        return format!("~/{rel_str}");
    }
    path.to_string_lossy().into_owned()
}
