// SPDX-License-Identifier: MPL-2.0

//! **Koru Code Home** (`1 · New project` and `2 · Set up project`).
//!
//! Hosted as an ordinary [`TabView::CodeHome`] singleton tab.
//!
//! - **Step 1 (`Start`)** presents *"What do you want to build?"*, a focused
//!   prompt box with a Continue button, two non-clickable template card rows
//!   (*Code project* and *Artifact project* — shown as upcoming starting points
//!   until templates land), and an *"Already have the code?"* footer with a live
//!   *Open a folder* link and a disabled *Clone from a Git URL* placeholder.
//! - **Step 2 (`Setup`)** lets the person refine the project name
//!   (auto-slugified until edited manually), folder mode (*New folder* or
//!   *Existing folder*; *Git URL* disabled), local host (*This PC*), coding
//!   agent, and whether to start in *Chat* or *Terminal*.

use std::path::PathBuf;

use koru_core::schema::WorkspaceDoc;
use koru_draw::geometry::Rect;
use koru_draw::text::TextEngine;
use koru_draw::{icons, inspect, scene, theme};
use koru_git::{is_valid_worktree_name, slugify_task};
use koru_session_protocol::ProjectId;
use koru_ui::button::{self, ButtonRole, draw_button_enabled};
use koru_ui::text_input::{InputStyle, TextInput};
use koru_workspace::Workspace;
use koru_workspace_host::View;
use koru_workspace_host::app::Wake;
use vello::Scene;
use vello::kurbo::Affine;
use winit::event::MouseScrollDelta;
use winit::keyboard::{Key, ModifiersState, NamedKey};
use winit::window::CursorIcon;

use crate::code::agent_picker::{AgentModelChoice, AgentModelPopover, draw_agent_mark};
use crate::code::dialog::AgentOption;

// ---------------------------------------------------------------- Layout tokens

const START_COL_W: f32 = 720.0;
const SETUP_COL_W: f32 = 600.0;
const SIDE_MARGIN: f32 = 24.0;
const START_GAP: f32 = 28.0;
const SETUP_GAP: f32 = 20.0;
const FIELD_GAP: f32 = 6.0;
const CARD_GAP: f32 = 10.0;
const CARD_PAD: f32 = 12.0;
const CARD_H: f32 = 104.0;
const INPUT_H: f32 = 32.0;
const SEG_H: f32 = 30.0;

// ---------------------------------------------------------------- Public types

/// Which Koru Code setup frame is shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CodeHomeStep {
    Start,
    Setup,
    NewWorktree,
    NewSession,
}

/// Context for the simplified **New worktree** page opened from a project row's `+`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewWorktreeContext {
    pub project_id: ProjectId,
    pub project_name: String,
    pub project_root: PathBuf,
    pub base: String,
    /// Parent directory where `<parent>/<worktree_name>` is created.
    /// Defaults to `<project_root>/.wt`.
    pub parent_folder: PathBuf,
    /// Whether the user picked a custom location via *Change*.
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

/// Where the project's code lives on Step 2.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FolderSource {
    /// Koru creates `<parent>/<name>` and runs `git init`.
    NewFolder,
    /// Koru opens an existing folder on disk.
    ExistingFolder,
}

/// Which surface opens first after project creation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StartSurface {
    Chat,
    Terminal,
}

/// Action emitted by [`CodeHomeView`] and drained by `MainView`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CodeHomeAction {
    /// Ask the shell to open the native OS folder picker.
    ///
    /// When `open_existing` is true (from Step 1's *"Open a folder"*), choosing
    /// a folder transitions into Step 2 in [`FolderSource::ExistingFolder`] mode
    /// with the project name seeded from the folder's basename. Otherwise it
    /// updates the parent directory (for *New folder* or *New worktree*) or
    /// chosen folder (for *Existing folder*).
    PickFolder {
        open_existing: bool,
        start: Option<PathBuf>,
    },
    /// Create or register the project and launch its initial surface.
    CreateProject {
        name: String,
        folder: PathBuf,
        create_new_folder: bool,
        task: Option<String>,
        agent: Option<AgentOption>,
        start_in: StartSurface,
    },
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
    /// User pressed Cancel on Step 2, New worktree, or New session.
    Cancel,
}

struct ProjectCard {
    icon: char,
    title: &'static str,
    desc: &'static str,
}

const CODE_CARDS: [ProjectCard; 4] = [
    ProjectCard {
        icon: icons::GLOBE,
        title: "Website",
        desc: "Pages, a landing site or a web app",
    },
    ProjectCard {
        icon: icons::DEVICES,
        title: "Mobile app",
        desc: "iOS, Android or both",
    },
    ProjectCard {
        icon: icons::CODE,
        title: "Backend",
        desc: "An API, a service or a worker",
    },
    ProjectCard {
        icon: icons::FOLDER,
        title: "Something else",
        desc: "Start empty and tell the agent",
    },
];

const ARTIFACT_CARDS: [ProjectCard; 4] = [
    ProjectCard {
        icon: icons::DOCUMENT,
        title: "Document",
        desc: "A report, spec or write-up",
    },
    ProjectCard {
        icon: icons::FILE_PPT,
        title: "Slides",
        desc: "A deck from your notes",
    },
    ProjectCard {
        icon: icons::TABLE,
        title: "Dashboard",
        desc: "Charts from a file or query",
    },
    ProjectCard {
        icon: icons::CANVAS,
        title: "Something else",
        desc: "A diagram, a tool, a prototype",
    },
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FocusTarget {
    StartPrompt,
    SetupName,
    SetupAgent,
    SetupCreate,
    SetupCancel,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HoverTarget {
    StartPrompt,
    StartContinue,
    StartOpenFolder,
    SetupBack,
    SetupName,
    SourceNew,
    SourceExisting,
    ChangeFolder,
    AgentSelect,
    StartInChat,
    StartInTerminal,
    Cancel,
    Create,
}

struct HitRects {
    start_prompt_box: Rect,
    start_prompt_input: Rect,
    start_continue: Rect,
    start_open_folder: Rect,
    setup_back: Rect,
    setup_name: Rect,
    source_new: Rect,
    source_existing: Rect,
    change_folder: Rect,
    agent_select: Rect,
    start_in_chat: Rect,
    start_in_terminal: Rect,
    cancel: Rect,
    create: Rect,
}

impl Default for HitRects {
    fn default() -> Self {
        let z = Rect::new(0.0, 0.0, 0.0, 0.0);
        Self {
            start_prompt_box: z,
            start_prompt_input: z,
            start_continue: z,
            start_open_folder: z,
            setup_back: z,
            setup_name: z,
            source_new: z,
            source_existing: z,
            change_folder: z,
            agent_select: z,
            start_in_chat: z,
            start_in_terminal: z,
            cancel: z,
            create: z,
        }
    }
}

impl HitRects {
    fn clear(&mut self) {
        *self = Self::default();
    }
}

/// Interactive view for Koru Code's home (*What do you want to build?*) and
/// *Set up project* steps.
pub struct CodeHomeView {
    engine: TextEngine,
    viewport: (f32, f32),
    scroll: f32,
    content_height: f32,
    step: CodeHomeStep,
    prompt_input: TextInput,
    /// Prompt carried over from Step 1 (sent to the agent if non-empty).
    initial_prompt: Option<String>,
    name_input: TextInput,
    name_edited_manually: bool,
    source: FolderSource,
    /// Parent folder used when `source == FolderSource::NewFolder`.
    parent_folder: PathBuf,
    /// Chosen folder used when `source == FolderSource::ExistingFolder`.
    existing_folder: Option<PathBuf>,
    /// Context when `step == CodeHomeStep::NewWorktree`.
    new_worktree: Option<NewWorktreeContext>,
    /// Context when `step == CodeHomeStep::NewSession`.
    new_session: Option<NewSessionContext>,
    agents: Vec<AgentOption>,
    selected_agent: usize,
    selected_model_label: Option<String>,
    agent_picker: AgentModelPopover,
    start_in: StartSurface,
    focus: FocusTarget,
    hover: Option<HoverTarget>,
    hits: HitRects,
    error: Option<String>,
    busy: bool,
    pending_action: Option<CodeHomeAction>,
}

impl CodeHomeView {
    pub fn new(agents: Vec<AgentOption>) -> Self {
        let mut engine = TextEngine::new();
        let prompt_input = TextInput::new(&mut engine, theme::role::ui());
        let name_input = TextInput::new(&mut engine, theme::role::ui());
        let selected_agent = agents.iter().position(|a| a.ready).unwrap_or(0);
        let parent_folder = default_projects_parent();
        Self {
            engine,
            viewport: (0.0, 0.0),
            scroll: 0.0,
            content_height: 0.0,
            step: CodeHomeStep::Start,
            prompt_input,
            initial_prompt: None,
            name_input,
            name_edited_manually: false,
            source: FolderSource::NewFolder,
            parent_folder,
            existing_folder: None,
            new_worktree: None,
            new_session: None,
            agents,
            selected_agent,
            selected_model_label: None,
            agent_picker: AgentModelPopover::default(),
            start_in: StartSurface::Chat,
            focus: FocusTarget::StartPrompt,
            hover: None,
            hits: HitRects::default(),
            error: None,
            busy: false,
            pending_action: None,
        }
    }

    #[cfg(test)]
    pub fn step(&self) -> CodeHomeStep {
        self.step
    }

    pub fn tab_title(&self) -> &'static str {
        match self.step {
            CodeHomeStep::NewWorktree => "New worktree",
            CodeHomeStep::NewSession => "New session",
            CodeHomeStep::Start | CodeHomeStep::Setup => "New project",
        }
    }

    /// Enter the simplified **New worktree** page for an existing Git project.
    pub fn enter_new_worktree(&mut self, ctx: NewWorktreeContext, default_agent: Option<&str>) {
        self.step = CodeHomeStep::NewWorktree;
        self.new_worktree = Some(ctx);
        self.new_session = None;
        self.initial_prompt = None;
        self.name_input.set_text(&mut self.engine, "");
        self.name_edited_manually = false;
        self.error = None;
        self.busy = false;
        self.scroll = 0.0;
        self.agent_picker.close();
        if let Some(agent_id) = default_agent
            && let Some(idx) = self.agents.iter().position(|a| a.id == agent_id)
        {
            self.selected_agent = idx;
            self.selected_model_label = None;
        }
        self.focus = FocusTarget::SetupName;
    }

    /// Enter the **New session** page for an existing worktree (Runs on, Agent,
    /// Chat | Terminal, Start session).
    pub fn enter_new_session(&mut self, ctx: NewSessionContext, default_agent: Option<&str>) {
        self.step = CodeHomeStep::NewSession;
        self.new_worktree = None;
        self.new_session = Some(ctx);
        self.initial_prompt = None;
        self.error = None;
        self.busy = false;
        self.scroll = 0.0;
        self.agent_picker.close();
        if let Some(agent_id) = default_agent
            && let Some(idx) = self.agents.iter().position(|a| a.id == agent_id)
        {
            self.selected_agent = idx;
            self.selected_model_label = None;
        }
        self.focus = FocusTarget::SetupCreate;
    }

    #[cfg(test)]
    pub fn source(&self) -> FolderSource {
        self.source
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
    }

    /// Reset back to Step 1 (e.g. when the person clicks `+` in Projects while
    /// a `CodeHome` tab is already open).
    pub fn reset_to_start(&mut self) {
        self.step = CodeHomeStep::Start;
        self.new_worktree = None;
        self.new_session = None;
        self.scroll = 0.0;
        self.initial_prompt = None;
        self.error = None;
        self.busy = false;
        self.agent_picker.close();
        self.focus = FocusTarget::StartPrompt;
    }

    /// Apply a folder returned by the native OS folder picker.
    pub fn apply_picked_folder(&mut self, folder: PathBuf, open_existing: bool) {
        self.error = None;
        if self.step == CodeHomeStep::NewWorktree {
            if let Some(ctx) = self.new_worktree.as_mut() {
                ctx.parent_folder = folder;
                ctx.custom_folder = true;
            }
            return;
        }
        if open_existing {
            self.initial_prompt = None;
            self.source = FolderSource::ExistingFolder;
            self.existing_folder = Some(folder.clone());
            if !self.name_edited_manually || self.name_input.raw_text().trim().is_empty() {
                if let Some(base) = folder.file_name().and_then(|n| n.to_str()) {
                    self.name_input.set_text(&mut self.engine, base);
                }
            }
            self.step = CodeHomeStep::Setup;
            self.scroll = 0.0;
            self.focus = FocusTarget::SetupName;
        } else {
            match self.source {
                FolderSource::NewFolder => {
                    self.parent_folder = folder;
                }
                FolderSource::ExistingFolder => {
                    self.existing_folder = Some(folder.clone());
                    if !self.name_edited_manually || self.name_input.raw_text().trim().is_empty() {
                        if let Some(base) = folder.file_name().and_then(|n| n.to_str()) {
                            self.name_input.set_text(&mut self.engine, base);
                        }
                    }
                }
            }
        }
    }

    pub fn set_error(&mut self, message: String) {
        self.busy = false;
        self.error = Some(message);
    }

    pub fn take_action(&mut self) -> Option<CodeHomeAction> {
        self.pending_action.take()
    }

    /// Transition from Step 1 (*What do you want to build?*) into Step 2 (*Set up project*).
    pub fn enter_setup_from_prompt(&mut self) {
        let prompt = self.prompt_input.raw_text().trim().to_owned();
        self.initial_prompt = (!prompt.is_empty()).then_some(prompt.clone());
        self.name_edited_manually = false;
        let slug = slugify_task(&prompt);
        self.name_input.set_text(&mut self.engine, &slug);
        self.source = FolderSource::NewFolder;
        self.error = None;
        self.busy = false;
        self.step = CodeHomeStep::Setup;
        self.scroll = 0.0;
        self.focus = FocusTarget::SetupName;
    }

    fn effective_folder_display(&self) -> Option<String> {
        if self.step == CodeHomeStep::NewWorktree {
            let ctx = self.new_worktree.as_ref()?;
            let raw_name = self.name_input.raw_text().trim();
            if raw_name.is_empty() {
                let mut shown = display_path(&ctx.parent_folder);
                if !shown.ends_with('/') && !shown.ends_with('\\') {
                    shown.push(std::path::MAIN_SEPARATOR);
                }
                return Some(shown);
            }
            return Some(display_path(&ctx.parent_folder.join(raw_name)));
        }
        match self.source {
            FolderSource::NewFolder => {
                let raw_name = self.name_input.raw_text().trim();
                let slug = if raw_name.is_empty() {
                    String::new()
                } else {
                    sanitize_folder_segment(raw_name)
                };
                if slug.is_empty() {
                    Some(display_path(&self.parent_folder))
                } else {
                    Some(display_path(&self.parent_folder.join(slug)))
                }
            }
            FolderSource::ExistingFolder => self.existing_folder.as_deref().map(display_path),
        }
    }

    fn can_submit(&self) -> bool {
        if self.busy {
            return false;
        }
        if self.step == CodeHomeStep::NewSession {
            return self.new_session.is_some();
        }
        let name = self.name_input.raw_text().trim();
        if name.is_empty() {
            return false;
        }
        if self.step == CodeHomeStep::NewWorktree {
            return self.new_worktree.is_some() && is_valid_worktree_name(name);
        }
        match self.source {
            FolderSource::NewFolder => !sanitize_folder_segment(name).is_empty(),
            FolderSource::ExistingFolder => self.existing_folder.is_some(),
        }
    }

    fn try_submit(&mut self) -> bool {
        if self.busy {
            return false;
        }
        if self.step == CodeHomeStep::NewSession {
            let Some(ctx) = self.new_session.clone() else {
                return false;
            };
            let agent = self.agents.get(self.selected_agent).cloned();
            self.error = None;
            self.pending_action = Some(CodeHomeAction::StartSession {
                project_id: ctx.project_id,
                worktree_path: ctx.worktree_path,
                worktree_name: ctx.worktree_name,
                agent,
                start_in: self.start_in,
            });
            return true;
        }
        let name = self.name_input.raw_text().trim().to_owned();
        if self.step == CodeHomeStep::NewWorktree {
            if name.is_empty() {
                self.error = Some("Enter a worktree name.".to_owned());
                self.focus = FocusTarget::SetupName;
                return true;
            }
            if !is_valid_worktree_name(&name) {
                self.error = Some(
                    "Worktree name cannot contain spaces or invalid path characters.".to_owned(),
                );
                self.focus = FocusTarget::SetupName;
                return true;
            }
            let Some(ctx) = self.new_worktree.clone() else {
                return false;
            };
            let agent = self.agents.get(self.selected_agent).cloned();
            self.error = None;
            self.busy = true;
            self.pending_action = Some(CodeHomeAction::CreateWorktree {
                project_id: ctx.project_id,
                name,
                base: ctx.base,
                folder: ctx.custom_folder.then_some(ctx.parent_folder),
                agent,
                start_in: self.start_in,
            });
            return true;
        }
        if name.is_empty() {
            self.error = Some("Enter a project name.".to_owned());
            self.focus = FocusTarget::SetupName;
            return true;
        }
        let folder = match self.source {
            FolderSource::NewFolder => {
                let seg = sanitize_folder_segment(&name);
                if seg.is_empty() {
                    self.error = Some("Project name must contain letters or digits.".to_owned());
                    self.focus = FocusTarget::SetupName;
                    return true;
                }
                self.parent_folder.join(seg)
            }
            FolderSource::ExistingFolder => match self.existing_folder.clone() {
                Some(path) => path,
                None => {
                    self.error = Some("Choose an existing folder first.".to_owned());
                    return true;
                }
            },
        };
        let task = self.initial_prompt.clone();
        let agent = self.agents.get(self.selected_agent).cloned();
        self.error = None;
        self.busy = true;
        self.pending_action = Some(CodeHomeAction::CreateProject {
            name,
            folder,
            create_new_folder: self.source == FolderSource::NewFolder,
            task,
            agent,
            start_in: self.start_in,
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

    fn hit_at(&self, x: f32, y: f32) -> Option<HoverTarget> {
        match self.step {
            CodeHomeStep::Start => {
                if self.hits.start_continue.contains(x, y) {
                    Some(HoverTarget::StartContinue)
                } else if self.hits.start_prompt_box.contains(x, y) {
                    Some(HoverTarget::StartPrompt)
                } else if self.hits.start_open_folder.contains(x, y) {
                    Some(HoverTarget::StartOpenFolder)
                } else {
                    // Cards and "Clone from a Git URL" are deliberately non-clickable.
                    None
                }
            }
            CodeHomeStep::Setup | CodeHomeStep::NewWorktree | CodeHomeStep::NewSession => {
                if self.step == CodeHomeStep::Setup && self.hits.setup_back.contains(x, y) {
                    Some(HoverTarget::SetupBack)
                } else if self.hits.setup_name.contains(x, y) {
                    Some(HoverTarget::SetupName)
                } else if self.step == CodeHomeStep::Setup && self.hits.source_new.contains(x, y) {
                    Some(HoverTarget::SourceNew)
                } else if self.step == CodeHomeStep::Setup
                    && self.hits.source_existing.contains(x, y)
                {
                    Some(HoverTarget::SourceExisting)
                } else if self.hits.change_folder.contains(x, y) {
                    Some(HoverTarget::ChangeFolder)
                } else if self.hits.agent_select.contains(x, y) {
                    Some(HoverTarget::AgentSelect)
                } else if self.hits.start_in_chat.contains(x, y) {
                    Some(HoverTarget::StartInChat)
                } else if self.hits.start_in_terminal.contains(x, y) {
                    Some(HoverTarget::StartInTerminal)
                } else if self.hits.cancel.contains(x, y) {
                    Some(HoverTarget::Cancel)
                } else if self.hits.create.contains(x, y) {
                    Some(HoverTarget::Create)
                } else {
                    None
                }
            }
        }
    }

    fn draw_start(&mut self, scene_out: &mut Scene, root: Affine, caret_on: bool) {
        let p = theme::p();
        let (vw, vh) = self.viewport;
        let col_w = (vw - SIDE_MARGIN * 2.0).clamp(320.0, START_COL_W);
        let col_x = ((vw - col_w) * 0.5).max(SIDE_MARGIN);

        // Estimate total content height so short viewports scroll and tall viewports
        // center comfortably near the upper third (matching the Pencil artboard).
        let estimated_h = 560.0_f32;
        let top_pad = ((vh - estimated_h) * 0.32).clamp(32.0, 96.0);
        let mut y = top_pad - self.scroll;

        let _col = inspect::scope(
            "CodeHomeStart",
            "column",
            root,
            scene::rect(col_x, y, col_w, estimated_h),
            |r| {
                r.property("step", "start", "onboarding step");
            },
        );

        // 1. Intro
        let title = self.engine.simple_layout(
            "What do you want to build?",
            theme::role::title().with_weight(theme::FontWeight::SemiBold),
        );
        scene::draw_layout(scene_out, root, &title, col_x, y, Some(p.text));
        y += title.height() + 6.0;

        let subtitle = self.engine.simple_layout_wrapped(
            "Start a project, then work on it with an agent in chat or in a terminal.",
            theme::role::ui(),
            col_w,
        );
        scene::draw_layout(scene_out, root, &subtitle, col_x, y, Some(p.text_dim));
        y += subtitle.height() + START_GAP;

        // 2. Prompt box (r = 10, pad = 14, gap = 28)
        let prompt_focused = self.focus == FocusTarget::StartPrompt;
        let prompt_pad = 14.0_f32;
        let input_h = 26.0_f32;
        let footer_h = 28.0_f32;
        let prompt_box_h = prompt_pad + input_h + 24.0 + footer_h + prompt_pad;
        let box_rect = Rect::new(col_x, y, col_w, prompt_box_h);
        self.hits.start_prompt_box = box_rect;

        {
            let _prompt_scope = inspect::scope(
                "PromptBox",
                "surface",
                root,
                scene::rect(box_rect.x, box_rect.y, box_rect.w, box_rect.h),
                |r| {
                    r.property("focused", prompt_focused, "prompt focus");
                },
            );
            let box_rr = scene::rrect(box_rect.x, box_rect.y, box_rect.w, box_rect.h, 10.0);
            scene::fill(scene_out, root, p.bg, &box_rr);
            let (stroke_color, stroke_w) = if prompt_focused {
                (p.accent, 1.5)
            } else {
                (p.control_border, 1.0)
            };
            scene::stroke(scene_out, root, stroke_color, stroke_w, &box_rr);

            let input_rect = Rect::new(
                box_rect.x + prompt_pad,
                box_rect.y + prompt_pad,
                box_rect.w - prompt_pad * 2.0,
                input_h,
            );
            self.hits.start_prompt_input = input_rect;
            let style = InputStyle::bare(theme::role::ui()).caret_shown(caret_on);
            self.prompt_input.draw(
                scene_out,
                root,
                &mut self.engine,
                input_rect,
                style,
                Some("New website for my pottery studio…"),
                prompt_focused,
            );

            // Footer row inside prompt box
            let foot_y = box_rect.y + box_rect.h - prompt_pad - footer_h;
            let foot_rect = Rect::new(
                box_rect.x + prompt_pad,
                foot_y,
                box_rect.w - prompt_pad * 2.0,
                footer_h,
            );
            let hint = self.engine.simple_layout(
                "Describe it, or pick a starting point below",
                theme::role::meta(),
            );
            let hy = scene::centre_y_in(&hint, foot_rect);
            scene::draw_layout(scene_out, root, &hint, foot_rect.x, hy, Some(p.text_dim));

            // Circular Continue button (28x28, r = 14)
            let btn_s = 28.0_f32;
            let btn_rect = Rect::new(foot_rect.x + foot_rect.w - btn_s, foot_rect.y, btn_s, btn_s);
            self.hits.start_continue = btn_rect;
            let btn_rr = scene::rrect(btn_rect.x, btn_rect.y, btn_rect.w, btn_rect.h, 14.0);
            scene::fill(scene_out, root, p.accent, &btn_rr);
            if self.hover == Some(HoverTarget::StartContinue) {
                scene::fill(scene_out, root, p.hover_tint, &btn_rr);
            }
            let arrow = self.engine.icon_layout(icons::ARROW_RIGHT, 14.0);
            let ax = btn_rect.x + (btn_rect.w - arrow.width()) * 0.5;
            let ay = scene::centre_y_in(&arrow, btn_rect);
            scene::draw_layout(scene_out, root, &arrow, ax, ay, Some(p.on_accent));
        }

        y += prompt_box_h + START_GAP;

        // 3. Code project cards (non-clickable)
        y = self.draw_card_group(
            scene_out,
            root,
            "CodeProjectCards",
            col_x,
            y,
            col_w,
            "Code project",
            "A folder or Git repository the agent writes code in",
            &CODE_CARDS,
        );
        y += START_GAP;

        // 4. Artifact project cards (non-clickable)
        y = self.draw_card_group(
            scene_out,
            root,
            "ArtifactProjectCards",
            col_x,
            y,
            col_w,
            "Artifact project",
            "Things the agent makes for you, kept in Koru. No repository needed",
            &ARTIFACT_CARDS,
        );
        y += START_GAP;

        // 5. Existing work footer (top hairline + Open a folder + disabled Clone from a Git URL)
        scene::fill(
            scene_out,
            root,
            p.panel_border,
            &scene::rect(col_x, y, col_w, 1.0),
        );
        y += 16.0;

        let row_h = 24.0_f32;
        let foot_row = Rect::new(col_x, y, col_w, row_h);
        let mut fx = col_x;

        let already = self
            .engine
            .simple_layout("Already have the code?", theme::role::ui());
        let ay = scene::centre_y_in(&already, foot_row);
        scene::draw_layout(scene_out, root, &already, fx, ay, Some(p.text_dim));
        fx += already.width() + 20.0;

        // Clickable: Open a folder
        let open_icon = self.engine.icon_layout(icons::FOLDER, 14.0);
        let open_label = self
            .engine
            .simple_layout("Open a folder", theme::role::ui());
        let open_w = open_icon.width() + 6.0 + open_label.width();
        let open_rect = Rect::new(fx - 4.0, foot_row.y, open_w + 8.0, row_h);
        self.hits.start_open_folder = open_rect;
        if self.hover == Some(HoverTarget::StartOpenFolder) {
            scene::fill(
                scene_out,
                root,
                p.hover_tint,
                &scene::rrect(open_rect.x, open_rect.y, open_rect.w, open_rect.h, 5.0),
            );
        }
        let oiy = scene::centre_y_in(&open_icon, foot_row);
        let oly = scene::centre_y_in(&open_label, foot_row);
        scene::draw_layout(scene_out, root, &open_icon, fx, oiy, Some(p.accent));
        scene::draw_layout(
            scene_out,
            root,
            &open_label,
            fx + open_icon.width() + 6.0,
            oly,
            Some(p.accent),
        );
        fx += open_w + 20.0;

        // Non-clickable dimmed: Clone from a Git URL
        let clone_icon = self.engine.icon_layout(icons::GIT_BRANCH, 14.0);
        let clone_label = self
            .engine
            .simple_layout("Clone from a Git URL", theme::role::ui());
        if fx + clone_icon.width() + 6.0 + clone_label.width() <= col_x + col_w {
            let ciy = scene::centre_y_in(&clone_icon, foot_row);
            let cly = scene::centre_y_in(&clone_label, foot_row);
            scene::draw_layout(scene_out, root, &clone_icon, fx, ciy, Some(p.placeholder));
            scene::draw_layout(
                scene_out,
                root,
                &clone_label,
                fx + clone_icon.width() + 6.0,
                cly,
                Some(p.placeholder),
            );
        }

        y += row_h + 32.0;
        self.content_height = y + self.scroll;
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_card_group(
        &mut self,
        scene_out: &mut Scene,
        root: Affine,
        scope_name: &'static str,
        x: f32,
        mut y: f32,
        w: f32,
        heading: &str,
        sub: &str,
        cards: &[ProjectCard; 4],
    ) -> f32 {
        let p = theme::p();
        let _group = inspect::scope(
            scope_name,
            "section",
            root,
            scene::rect(x, y, w, 24.0 + 10.0 + CARD_H),
            |r| {
                r.property("clickable", false, "templates pending");
            },
        );

        let h_layout = self
            .engine
            .simple_layout(heading, theme::role::section_heading());
        let sub_layout = self.engine.simple_layout(sub, theme::role::meta());
        let header_h = h_layout.height().max(sub_layout.height());
        scene::draw_layout(scene_out, root, &h_layout, x, y, Some(p.text));
        let sub_x = x + h_layout.width() + 8.0;
        if sub_x + sub_layout.width() <= x + w {
            let sub_y = y + (h_layout.height() - sub_layout.height()) * 0.5 + 1.0;
            scene::draw_layout(scene_out, root, &sub_layout, sub_x, sub_y, Some(p.text_dim));
        }
        y += header_h + 10.0;

        let card_w = (w - CARD_GAP * 3.0) / 4.0;
        for (i, card) in cards.iter().enumerate() {
            let cx = x + i as f32 * (card_w + CARD_GAP);
            let card_rect = Rect::new(cx, y, card_w, CARD_H);
            let rr = scene::rrect(card_rect.x, card_rect.y, card_rect.w, card_rect.h, 8.0);
            scene::fill(scene_out, root, p.bg, &rr);
            scene::stroke(scene_out, root, p.panel_border, 1.0, &rr);

            let inner_x = card_rect.x + CARD_PAD;
            let inner_w = (card_rect.w - CARD_PAD * 2.0).max(24.0);
            let mut cy = card_rect.y + CARD_PAD;

            let ico = self.engine.icon_layout(card.icon, 18.0);
            scene::draw_layout(scene_out, root, &ico, inner_x, cy, Some(p.text_dim));
            cy += ico.height() + 8.0;

            let title = self
                .engine
                .simple_layout(card.title, theme::role::section_heading());
            scene::draw_layout(scene_out, root, &title, inner_x, cy, Some(p.text));
            cy += title.height() + 4.0;

            let desc = self.engine.simple_layout_wrapped(
                card.desc,
                theme::role::meta().with_weight(theme::FontWeight::Regular),
                inner_w,
            );
            scene::draw_layout(scene_out, root, &desc, inner_x, cy, Some(p.text_dim));
        }

        y + CARD_H
    }

    fn draw_setup(&mut self, scene_out: &mut Scene, root: Affine, caret_on: bool) {
        let p = theme::p();
        let (vw, vh) = self.viewport;
        let col_w = (vw - SIDE_MARGIN * 2.0).clamp(320.0, SETUP_COL_W);
        let col_x = ((vw - col_w) * 0.5).max(SIDE_MARGIN);
        let estimated_h = 470.0_f32;
        let top_pad = ((vh - estimated_h) * 0.22).clamp(24.0, 64.0);
        let mut y = top_pad - self.scroll;

        let _col = inspect::scope(
            "CodeHomeSetup",
            "column",
            root,
            scene::rect(col_x, y, col_w, estimated_h),
            |r| {
                r.property("step", "setup", "onboarding step");
            },
        );

        let is_worktree = self.step == CodeHomeStep::NewWorktree;
        let is_session = self.step == CodeHomeStep::NewSession;

        // 1. Back link (< New project) or project/worktree context label
        if is_session {
            if let Some((project_name, worktree_name)) = self
                .new_session
                .as_ref()
                .map(|c| (c.project_name.clone(), c.worktree_name.clone()))
            {
                let proj_icon = self.engine.icon_layout(icons::FOLDER, 14.0);
                let label = format!("{project_name} / {worktree_name}");
                let proj_label = self.engine.simple_layout(&label, theme::role::ui());
                let row_h = 24.0_f32;
                let row_rect = Rect::new(col_x, y, col_w, row_h);
                let piy = scene::centre_y_in(&proj_icon, row_rect);
                let ply = scene::centre_y_in(&proj_label, row_rect);
                scene::draw_layout(scene_out, root, &proj_icon, col_x, piy, Some(p.text_dim));
                scene::draw_layout(
                    scene_out,
                    root,
                    &proj_label,
                    col_x + proj_icon.width() + 6.0,
                    ply,
                    Some(p.text_dim),
                );
                y += row_h + 12.0;
            }
        } else if is_worktree {
            if let Some(project_name) = self.new_worktree.as_ref().map(|c| c.project_name.clone()) {
                let proj_icon = self.engine.icon_layout(icons::FOLDER, 14.0);
                let proj_label = self.engine.simple_layout(&project_name, theme::role::ui());
                let row_h = 24.0_f32;
                let row_rect = Rect::new(col_x, y, col_w, row_h);
                let piy = scene::centre_y_in(&proj_icon, row_rect);
                let ply = scene::centre_y_in(&proj_label, row_rect);
                scene::draw_layout(scene_out, root, &proj_icon, col_x, piy, Some(p.text_dim));
                scene::draw_layout(
                    scene_out,
                    root,
                    &proj_label,
                    col_x + proj_icon.width() + 6.0,
                    ply,
                    Some(p.text_dim),
                );
                y += row_h + 12.0;
            }
        } else {
            let back_icon = self.engine.icon_layout(icons::CARET_LEFT, 14.0);
            let back_label = self.engine.simple_layout("New project", theme::role::ui());
            let back_h = 24.0_f32;
            let back_w = back_icon.width() + 6.0 + back_label.width() + 8.0;
            let back_rect = Rect::new(col_x - 4.0, y, back_w, back_h);
            self.hits.setup_back = back_rect;
            let back_hot = self.hover == Some(HoverTarget::SetupBack);
            if back_hot {
                scene::fill(
                    scene_out,
                    root,
                    p.hover_tint,
                    &scene::rrect(back_rect.x, back_rect.y, back_rect.w, back_rect.h, 5.0),
                );
            }
            let back_color = if back_hot { p.text } else { p.text_dim };
            let biy = scene::centre_y_in(&back_icon, back_rect);
            let bly = scene::centre_y_in(&back_label, back_rect);
            scene::draw_layout(scene_out, root, &back_icon, col_x, biy, Some(back_color));
            scene::draw_layout(
                scene_out,
                root,
                &back_label,
                col_x + back_icon.width() + 6.0,
                bly,
                Some(back_color),
            );
            y += back_h + 12.0;
        }

        // 2. Title: [Folder] New project  /  [GitBranch] New worktree  /  [Terminal] New session
        let title_icon = self.engine.icon_layout(
            if is_session {
                icons::TERMINAL
            } else if is_worktree {
                icons::GIT_BRANCH
            } else {
                icons::FOLDER
            },
            22.0,
        );
        let title_text = self.engine.simple_layout(
            if is_session {
                "New session"
            } else if is_worktree {
                "New worktree"
            } else {
                "New project"
            },
            theme::role::subtitle().with_weight(theme::FontWeight::SemiBold),
        );
        let title_h = title_text.height().max(title_icon.height());
        let title_rect = Rect::new(col_x, y, col_w, title_h);
        let tiy = scene::centre_y_in(&title_icon, title_rect);
        let tty = scene::centre_y_in(&title_text, title_rect);
        scene::draw_layout(scene_out, root, &title_icon, col_x, tiy, Some(p.text_dim));
        scene::draw_layout(
            scene_out,
            root,
            &title_text,
            col_x + title_icon.width() + 10.0,
            tty,
            Some(p.text),
        );
        y += title_h + SETUP_GAP;

        if !is_session {
            // 3. Name / Worktree name
            y = self.draw_field_label_with_hint(
                scene_out,
                root,
                col_x,
                y,
                col_w,
                if is_worktree { "Worktree name" } else { "Name" },
                None,
            );
            let name_rect = Rect::new(col_x, y, col_w, INPUT_H);
            self.hits.setup_name = name_rect;
            let name_focused = self.focus == FocusTarget::SetupName;
            self.name_input.draw(
                scene_out,
                root,
                &mut self.engine,
                name_rect,
                InputStyle::form(name_focused).caret_shown(caret_on),
                Some(if is_worktree {
                    "fix-login-bug"
                } else {
                    "pottery-studio"
                }),
                name_focused,
            );
            y += INPUT_H + SETUP_GAP;

            // 5. Where the code lives
            y = self.draw_field_label_with_hint(
                scene_out,
                root,
                col_x,
                y,
                col_w,
                "Where the code lives",
                None,
            );
            if !is_worktree {
                // Segmented switch: [New folder] [Existing folder] [Git URL (disabled)]
                let seg_rect = Rect::new(col_x, y, col_w, SEG_H);
                let seg_rr = scene::rrect(seg_rect.x, seg_rect.y, seg_rect.w, seg_rect.h, 6.0);
                scene::fill(scene_out, root, p.ground, &seg_rr);
                scene::stroke(scene_out, root, p.panel_border, 1.0, &seg_rr);

                let pad = 2.0_f32;
                let inner_w = seg_rect.w - pad * 2.0;
                let seg_w = (inner_w - 4.0) / 3.0;
                let seg_h = seg_rect.h - pad * 2.0;
                let seg_y = seg_rect.y + pad;

                let new_rect = Rect::new(seg_rect.x + pad, seg_y, seg_w, seg_h);
                let existing_rect = Rect::new(new_rect.x + seg_w + 2.0, seg_y, seg_w, seg_h);
                let git_rect = Rect::new(existing_rect.x + seg_w + 2.0, seg_y, seg_w, seg_h);
                self.hits.source_new = new_rect;
                self.hits.source_existing = existing_rect;

                self.draw_segment_pill(
                    scene_out,
                    root,
                    new_rect,
                    None,
                    "New folder",
                    self.source == FolderSource::NewFolder,
                    self.hover == Some(HoverTarget::SourceNew),
                    true,
                );
                self.draw_segment_pill(
                    scene_out,
                    root,
                    existing_rect,
                    None,
                    "Existing folder",
                    self.source == FolderSource::ExistingFolder,
                    self.hover == Some(HoverTarget::SourceExisting),
                    true,
                );
                self.draw_segment_pill(
                    scene_out, root, git_rect, None, "Git URL", false, false, false,
                );
                y += SEG_H + 8.0;
            }

            // Folder display row
            let folder_row = Rect::new(col_x, y, col_w, INPUT_H);
            let folder_rr =
                scene::rrect(folder_row.x, folder_row.y, folder_row.w, folder_row.h, 6.0);
            scene::fill(scene_out, root, p.bg, &folder_rr);
            scene::stroke(scene_out, root, p.control_border, 1.0, &folder_rr);

            let f_icon = self.engine.icon_layout(icons::FOLDER, 14.0);
            let fiy = scene::centre_y_in(&f_icon, folder_row);
            scene::draw_layout(
                scene_out,
                root,
                &f_icon,
                folder_row.x + 10.0,
                fiy,
                Some(p.text_dim),
            );

            let change_label = self.engine.simple_layout("Change", theme::role::ui());
            let change_w = change_label.width() + 12.0;
            let change_rect = Rect::new(
                folder_row.x + folder_row.w - 4.0 - change_w,
                folder_row.y + 3.0,
                change_w,
                folder_row.h - 6.0,
            );
            self.hits.change_folder = change_rect;
            if self.hover == Some(HoverTarget::ChangeFolder) {
                scene::fill(
                    scene_out,
                    root,
                    p.hover_tint,
                    &scene::rrect(
                        change_rect.x,
                        change_rect.y,
                        change_rect.w,
                        change_rect.h,
                        4.0,
                    ),
                );
            }
            let cly = scene::centre_y_in(&change_label, change_rect);
            scene::draw_layout(
                scene_out,
                root,
                &change_label,
                change_rect.x + 6.0,
                cly,
                Some(p.accent),
            );

            let path_x = folder_row.x + 10.0 + f_icon.width() + 8.0;
            let path_max_w = (change_rect.x - 8.0 - path_x).max(40.0);
            let (path_str, path_color) = match self.effective_folder_display() {
                Some(path) => (path, p.text),
                None => ("Choose a folder…".to_owned(), p.placeholder),
            };
            let elided = self
                .engine
                .elided(&path_str, theme::role::meta(), path_max_w);
            let path_layout = self.engine.simple_layout(&elided, theme::role::meta());
            let ply = scene::centre_y_in(&path_layout, folder_row);
            scene::draw_layout(scene_out, root, &path_layout, path_x, ply, Some(path_color));

            y += INPUT_H + 6.0;
            let folder_hint_text = if is_worktree {
                "Koru creates a new Git worktree and branch in this folder."
            } else {
                match self.source {
                    FolderSource::NewFolder => {
                        "Koru creates the folder and starts a Git repository in it."
                    }
                    FolderSource::ExistingFolder => {
                        "Koru opens this folder and shows its Git worktrees if it is a repository."
                    }
                }
            };
            let folder_hint =
                self.engine
                    .simple_layout_wrapped(folder_hint_text, theme::role::meta(), col_w);
            scene::draw_layout(scene_out, root, &folder_hint, col_x, y, Some(p.text_dim));
            y += folder_hint.height() + SETUP_GAP;
        }

        // 6. Runs on (local PC only per A2)
        y = self.draw_field_label_with_hint(scene_out, root, col_x, y, col_w, "Runs on", None);
        let host_box = Rect::new(col_x, y, col_w, 36.0);
        let host_rr = scene::rrect(host_box.x, host_box.y, host_box.w, host_box.h, 6.0);
        scene::fill(scene_out, root, p.bg, &host_rr);
        scene::stroke(scene_out, root, p.panel_border, 1.0, &host_rr);

        let host_row = Rect::new(host_box.x + 3.0, host_box.y + 3.0, host_box.w - 6.0, 30.0);
        scene::fill(
            scene_out,
            root,
            p.row_chosen,
            &scene::rrect(host_row.x, host_row.y, host_row.w, host_row.h, 4.0),
        );
        let desk_icon = self.engine.icon_layout(icons::DESKTOP, 14.0);
        let diy = scene::centre_y_in(&desk_icon, host_row);
        scene::draw_layout(
            scene_out,
            root,
            &desk_icon,
            host_row.x + 8.0,
            diy,
            Some(p.text),
        );

        let this_pc = self.engine.simple_layout("This PC", theme::role::ui());
        let tpy = scene::centre_y_in(&this_pc, host_row);
        let pc_x = host_row.x + 8.0 + desk_icon.width() + 8.0;
        scene::draw_layout(scene_out, root, &this_pc, pc_x, tpy, Some(p.text));

        let os_label = self
            .engine
            .simple_layout(current_os_name(), theme::role::meta());
        let osy = scene::centre_y_in(&os_label, host_row);
        scene::draw_layout(
            scene_out,
            root,
            &os_label,
            pc_x + this_pc.width() + 8.0,
            osy,
            Some(p.text_dim),
        );

        let check_icon = self.engine.icon_layout(icons::CHECK, 14.0);
        let cky = scene::centre_y_in(&check_icon, host_row);
        scene::draw_layout(
            scene_out,
            root,
            &check_icon,
            host_row.x + host_row.w - 8.0 - check_icon.width(),
            cky,
            Some(p.accent),
        );
        y += host_box.h + SETUP_GAP;

        // 7. Agent + Start in side-by-side row
        let split_gap = 16.0_f32;
        let left_w = (col_w - split_gap) * 0.54;
        let right_w = col_w - split_gap - left_w;
        let right_x = col_x + left_w + split_gap;

        let agent_lbl = self
            .engine
            .simple_layout("Agent", theme::role::section_heading());
        let start_lbl = self
            .engine
            .simple_layout("Start in", theme::role::section_heading());
        scene::draw_layout(scene_out, root, &agent_lbl, col_x, y, Some(p.text));
        scene::draw_layout(scene_out, root, &start_lbl, right_x, y, Some(p.text));
        y += agent_lbl.height() + FIELD_GAP;

        // Agent selector box (opens the floating Agent & Model picker popover)
        let agent_rect = Rect::new(col_x, y, left_w, INPUT_H);
        self.hits.agent_select = agent_rect;
        let agent_rr = scene::rrect(agent_rect.x, agent_rect.y, agent_rect.w, agent_rect.h, 6.0);
        scene::fill(scene_out, root, p.bg, &agent_rr);
        if self.hover == Some(HoverTarget::AgentSelect) && !self.agent_picker.is_open() {
            scene::fill(scene_out, root, p.hover_tint, &agent_rr);
        }
        let agent_border = if self.focus == FocusTarget::SetupAgent || self.agent_picker.is_open() {
            p.accent
        } else {
            p.control_border
        };
        scene::stroke(scene_out, root, agent_border, 1.0, &agent_rr);

        let selected_agent_id = self
            .agents
            .get(self.selected_agent)
            .map(|a| a.id.as_str())
            .unwrap_or("agent-claude")
            .to_owned();
        let mark_box = Rect::new(
            agent_rect.x + 10.0,
            agent_rect.y + (agent_rect.h - 15.0) * 0.5,
            15.0,
            15.0,
        );
        draw_agent_mark(
            scene_out,
            root,
            &mut self.engine,
            &selected_agent_id,
            mark_box,
            p.text,
        );

        let caret_glyph = if self.agent_picker.is_open() {
            icons::CARET_UP
        } else {
            icons::CARET_DOWN
        };
        let caret = self.engine.icon_layout(caret_glyph, 12.0);
        let cty = scene::centre_y_in(&caret, agent_rect);
        let caret_x = agent_rect.x + agent_rect.w - 10.0 - caret.width();
        scene::draw_layout(scene_out, root, &caret, caret_x, cty, Some(p.text_dim));

        let selected_opt = self.agents.get(self.selected_agent);
        let agent_base = selected_opt.map(|a| a.label.as_str()).unwrap_or("Claude");
        let mut parts: Vec<String> = vec![agent_base.to_owned()];
        if let Some(model_lbl) = &self.selected_model_label {
            parts.push(model_lbl.clone());
        }
        if let Some(opt) = selected_opt {
            if opt.reasoning != koru_ai_core::ReasoningChoice::Default {
                parts.push(crate::code::agent_picker::effort_short_word(
                    crate::format::lang(),
                    opt.reasoning,
                ));
            }
            if opt.fast == Some(true) {
                parts.push("Fast".to_owned());
            }
        }
        let agent_display = parts.join(" · ");
        let label_x = mark_box.x + mark_box.w + 8.0;
        let max_label_w = (caret_x - 8.0 - label_x).max(20.0);
        let elided_agent = self
            .engine
            .elided(&agent_display, theme::role::ui(), max_label_w);
        let agent_layout = self.engine.simple_layout(&elided_agent, theme::role::ui());
        let aly = scene::centre_y_in(&agent_layout, agent_rect);
        scene::draw_layout(scene_out, root, &agent_layout, label_x, aly, Some(p.text));

        // Start in segmented toggle: [Chat | Terminal]
        let start_seg = Rect::new(right_x, y, right_w, INPUT_H);
        let start_rr = scene::rrect(start_seg.x, start_seg.y, start_seg.w, start_seg.h, 6.0);
        scene::fill(scene_out, root, p.ground, &start_rr);
        scene::stroke(scene_out, root, p.panel_border, 1.0, &start_rr);

        let half_w = (start_seg.w - 6.0) * 0.5;
        let chat_rect = Rect::new(start_seg.x + 2.0, start_seg.y + 2.0, half_w, INPUT_H - 4.0);
        let term_rect = Rect::new(
            chat_rect.x + half_w + 2.0,
            start_seg.y + 2.0,
            half_w,
            INPUT_H - 4.0,
        );
        self.hits.start_in_chat = chat_rect;
        self.hits.start_in_terminal = term_rect;

        self.draw_segment_pill(
            scene_out,
            root,
            chat_rect,
            Some(icons::CHAT_CIRCLE),
            "Chat",
            self.start_in == StartSurface::Chat,
            self.hover == Some(HoverTarget::StartInChat),
            true,
        );
        self.draw_segment_pill(
            scene_out,
            root,
            term_rect,
            Some(icons::TERMINAL),
            "Terminal",
            self.start_in == StartSurface::Terminal,
            self.hover == Some(HoverTarget::StartInTerminal),
            true,
        );

        y += INPUT_H + 6.0;
        let start_hint = self.engine.simple_layout_wrapped(
            "Chat shows the agent's steps and asks before it runs things. Terminal is the agent's own command line.",
            theme::role::meta(),
            col_w,
        );
        scene::draw_layout(scene_out, root, &start_hint, col_x, y, Some(p.text_dim));
        y += start_hint.height() + 12.0;

        // Optional error notice
        if let Some(err) = self.error.clone() {
            let err_layout = self
                .engine
                .simple_layout_wrapped(&err, theme::role::meta(), col_w);
            scene::draw_layout(scene_out, root, &err_layout, col_x, y, Some(p.notice_fg));
            y += err_layout.height() + 10.0;
        }

        // 8. Action buttons (right-aligned: Cancel, Create project / Create worktree / Start session)
        y += 8.0;
        let create_label = if self.busy {
            if is_session {
                "Starting…"
            } else {
                "Creating…"
            }
        } else if is_session {
            "Start session"
        } else if is_worktree {
            "Create worktree"
        } else {
            "Create project"
        };
        let cancel_label = "Cancel";
        let create_w = button::button_width(&mut self.engine, create_label).max(120.0);
        let cancel_w = button::button_width(&mut self.engine, cancel_label).max(76.0);
        let btn_h = 32.0_f32;
        let create_x = col_x + col_w - create_w;
        let cancel_x = create_x - 10.0 - cancel_w;

        let cancel_rect = Rect::new(cancel_x, y, cancel_w, btn_h);
        let create_rect = Rect::new(create_x, y, create_w, btn_h);
        self.hits.cancel = cancel_rect;
        self.hits.create = create_rect;

        draw_button_enabled(
            scene_out,
            root,
            &mut self.engine,
            cancel_rect,
            cancel_label,
            ButtonRole::Secondary,
            self.hover == Some(HoverTarget::Cancel),
            self.focus == FocusTarget::SetupCancel,
            !self.busy,
        );
        let can_submit = self.can_submit();
        draw_button_enabled(
            scene_out,
            root,
            &mut self.engine,
            create_rect,
            create_label,
            ButtonRole::Primary,
            self.hover == Some(HoverTarget::Create),
            self.focus == FocusTarget::SetupCreate,
            can_submit,
        );

        y += btn_h + 32.0;
        self.content_height = y + self.scroll;
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_field_label_with_hint(
        &mut self,
        scene_out: &mut Scene,
        root: Affine,
        x: f32,
        y: f32,
        w: f32,
        label: &str,
        hint: Option<&str>,
    ) -> f32 {
        let p = theme::p();
        let lbl = self
            .engine
            .simple_layout(label, theme::role::section_heading());
        scene::draw_layout(scene_out, root, &lbl, x, y, Some(p.text));
        if let Some(hint_str) = hint {
            let h = self.engine.simple_layout(hint_str, theme::role::meta());
            let hx = x + lbl.width() + 8.0;
            if hx + h.width() <= x + w {
                let hy = y + (lbl.height() - h.height()) * 0.5;
                scene::draw_layout(scene_out, root, &h, hx, hy, Some(p.text_dim));
            }
        }
        y + lbl.height() + FIELD_GAP
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_segment_pill(
        &mut self,
        scene_out: &mut Scene,
        root: Affine,
        rect: Rect,
        icon: Option<char>,
        label: &str,
        active: bool,
        hovered: bool,
        enabled: bool,
    ) {
        let p = theme::p();
        let rr = scene::rrect(rect.x, rect.y, rect.w, rect.h, 4.0);
        if active {
            scene::fill(scene_out, root, p.bg, &rr);
            scene::stroke(scene_out, root, p.panel_border, 0.5, &rr);
        } else if hovered && enabled {
            scene::fill(scene_out, root, p.hover_tint, &rr);
        }

        let fg = if !enabled {
            p.placeholder
        } else if active {
            p.text
        } else {
            p.text_dim
        };

        let text_layout = self.engine.simple_layout(label, theme::role::ui());
        if let Some(ico_ch) = icon {
            let ico_layout = self.engine.icon_layout(ico_ch, 14.0);
            let total_w = ico_layout.width() + 6.0 + text_layout.width();
            let start_x = rect.x + (rect.w - total_w) * 0.5;
            let iy = scene::centre_y_in(&ico_layout, rect);
            let ty = scene::centre_y_in(&text_layout, rect);
            scene::draw_layout(scene_out, root, &ico_layout, start_x, iy, Some(fg));
            scene::draw_layout(
                scene_out,
                root,
                &text_layout,
                start_x + ico_layout.width() + 6.0,
                ty,
                Some(fg),
            );
        } else {
            let start_x = rect.x + (rect.w - text_layout.width()) * 0.5;
            let ty = scene::centre_y_in(&text_layout, rect);
            scene::draw_layout(scene_out, root, &text_layout, start_x, ty, Some(fg));
        }
    }

    fn cycle_setup_focus(&mut self, reverse: bool) {
        const ORDER: [FocusTarget; 4] = [
            FocusTarget::SetupName,
            FocusTarget::SetupAgent,
            FocusTarget::SetupCreate,
            FocusTarget::SetupCancel,
        ];
        let idx = ORDER.iter().position(|f| *f == self.focus).unwrap_or(0);
        let next = if reverse {
            (idx + ORDER.len() - 1) % ORDER.len()
        } else {
            (idx + 1) % ORDER.len()
        };
        self.focus = ORDER[next];
    }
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
        match self.step {
            CodeHomeStep::Start => match key {
                Key::Named(NamedKey::Enter) => {
                    self.enter_setup_from_prompt();
                    true
                }
                _ => {
                    self.focus = FocusTarget::StartPrompt;
                    self.prompt_input.key(&mut self.engine, key, text, mods);
                    true
                }
            },
            CodeHomeStep::Setup | CodeHomeStep::NewWorktree | CodeHomeStep::NewSession => {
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
                    if handled {
                        return true;
                    }
                }
                if matches!(key, Key::Named(NamedKey::Escape)) {
                    if matches!(
                        self.step,
                        CodeHomeStep::NewWorktree | CodeHomeStep::NewSession
                    ) {
                        self.pending_action = Some(CodeHomeAction::Cancel);
                    } else {
                        self.step = CodeHomeStep::Start;
                        self.scroll = 0.0;
                        self.focus = FocusTarget::StartPrompt;
                    }
                    return true;
                }
                if matches!(key, Key::Named(NamedKey::Enter)) && koru_keys::has_primary(mods) {
                    return self.try_submit();
                }
                if matches!(key, Key::Named(NamedKey::Tab)) {
                    self.cycle_setup_focus(mods.shift_key());
                    return true;
                }
                match self.focus {
                    FocusTarget::SetupName => {
                        if matches!(key, Key::Named(NamedKey::Enter)) {
                            return self.try_submit();
                        }
                        let before = self.name_input.raw_text().to_owned();
                        self.name_input.key(&mut self.engine, key, text, mods);
                        if self.name_input.raw_text() != before {
                            self.name_edited_manually = true;
                        }
                        true
                    }
                    FocusTarget::SetupAgent => {
                        if matches!(
                            key,
                            Key::Named(NamedKey::Space | NamedKey::Enter | NamedKey::ArrowDown)
                        ) {
                            self.toggle_agent_picker();
                            return true;
                        }
                        false
                    }
                    FocusTarget::SetupCreate => {
                        if matches!(key, Key::Named(NamedKey::Enter | NamedKey::Space)) {
                            return self.try_submit();
                        }
                        false
                    }
                    FocusTarget::SetupCancel => {
                        if matches!(key, Key::Named(NamedKey::Enter | NamedKey::Space)) {
                            self.pending_action = Some(CodeHomeAction::Cancel);
                            return true;
                        }
                        false
                    }
                    FocusTarget::StartPrompt => false,
                }
            }
        }
    }

    fn mouse_down(&mut self, _ws: &mut WorkspaceDoc, x: f32, y: f32, _ctrl: bool) -> bool {
        if self.busy {
            return true;
        }
        if self.agent_picker.is_open() {
            // Clicking the trigger itself toggles closed cleanly.
            if self.hits.agent_select.contains(x, y) {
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
            if consumed {
                return true;
            }
        }
        match self.hit_at(x, y) {
            Some(HoverTarget::StartPrompt) => {
                self.focus = FocusTarget::StartPrompt;
                self.prompt_input
                    .click(&mut self.engine, self.hits.start_prompt_input, x, y);
                true
            }
            Some(HoverTarget::StartContinue) => {
                self.enter_setup_from_prompt();
                true
            }
            Some(HoverTarget::StartOpenFolder) => {
                self.pending_action = Some(CodeHomeAction::PickFolder {
                    open_existing: true,
                    start: None,
                });
                true
            }
            Some(HoverTarget::SetupBack) => {
                self.step = CodeHomeStep::Start;
                self.scroll = 0.0;
                self.focus = FocusTarget::StartPrompt;
                true
            }
            Some(HoverTarget::SetupName) => {
                self.focus = FocusTarget::SetupName;
                self.name_input
                    .click(&mut self.engine, self.hits.setup_name, x, y);
                true
            }
            Some(HoverTarget::SourceNew) => {
                self.source = FolderSource::NewFolder;
                self.error = None;
                true
            }
            Some(HoverTarget::SourceExisting) => {
                self.source = FolderSource::ExistingFolder;
                self.error = None;
                true
            }
            Some(HoverTarget::ChangeFolder) => {
                let start = if self.step == CodeHomeStep::NewWorktree {
                    self.new_worktree
                        .as_ref()
                        .map(|ctx| ctx.parent_folder.clone())
                } else {
                    match self.source {
                        FolderSource::NewFolder => Some(self.parent_folder.clone()),
                        FolderSource::ExistingFolder => self.existing_folder.clone(),
                    }
                };
                self.pending_action = Some(CodeHomeAction::PickFolder {
                    open_existing: false,
                    start,
                });
                true
            }
            Some(HoverTarget::AgentSelect) => {
                self.focus = FocusTarget::SetupAgent;
                self.toggle_agent_picker();
                true
            }
            Some(HoverTarget::StartInChat) => {
                self.start_in = StartSurface::Chat;
                true
            }
            Some(HoverTarget::StartInTerminal) => {
                self.start_in = StartSurface::Terminal;
                true
            }
            Some(HoverTarget::Cancel) => {
                self.pending_action = Some(CodeHomeAction::Cancel);
                true
            }
            Some(HoverTarget::Create) => self.try_submit(),
            None => false,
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
            let next = if self.hits.agent_select.contains(x, y) {
                Some(HoverTarget::AgentSelect)
            } else {
                None
            };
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
            if self.hover == Some(HoverTarget::AgentSelect) {
                return koru_ui::cursor::PRESS;
            }
            return icon;
        }
        match self.hover {
            Some(HoverTarget::StartPrompt | HoverTarget::SetupName) => CursorIcon::Text,
            Some(
                HoverTarget::StartContinue
                | HoverTarget::StartOpenFolder
                | HoverTarget::SetupBack
                | HoverTarget::SourceNew
                | HoverTarget::SourceExisting
                | HoverTarget::ChangeFolder
                | HoverTarget::AgentSelect
                | HoverTarget::StartInChat
                | HoverTarget::StartInTerminal
                | HoverTarget::Cancel
                | HoverTarget::Create,
            ) => koru_ui::cursor::PRESS,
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
        self.hits.clear();

        match self.step {
            CodeHomeStep::Start => self.draw_start(scene_out, root, caret_on),
            CodeHomeStep::Setup | CodeHomeStep::NewWorktree | CodeHomeStep::NewSession => {
                self.draw_setup(scene_out, root, caret_on);
                if self.agent_picker.is_open() {
                    let selected_model = self
                        .agents
                        .get(self.selected_agent)
                        .map(|a| a.model.clone())
                        .unwrap_or_default();
                    self.agent_picker.draw(
                        scene_out,
                        root,
                        &mut self.engine,
                        self.hits.agent_select,
                        self.viewport,
                        &self.agents,
                        self.selected_agent,
                        &selected_model,
                        caret_on,
                    );
                }
            }
        }
    }
}

fn default_projects_parent() -> PathBuf {
    #[cfg(windows)]
    let home = std::env::var_os("USERPROFILE").map(PathBuf::from);
    #[cfg(not(windows))]
    let home = std::env::var_os("HOME").map(PathBuf::from);
    match home {
        Some(h) => h.join("projects"),
        None => PathBuf::from("projects"),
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

fn sanitize_folder_segment(name: &str) -> String {
    let slug = slugify_task(name);
    if !slug.is_empty() {
        return slug;
    }
    name.chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect()
}

fn current_os_name() -> &'static str {
    if cfg!(target_os = "windows") {
        "Windows"
    } else if cfg!(target_os = "macos") {
        "macOS"
    } else {
        "Linux"
    }
}
