// SPDX-License-Identifier: MPL-2.0
//! Local subscription test. Only a short-lived test capability leaves the
//! desktop. No account session, raw IDs, or chat data. This path never
//! enters the actual placement worker.
use super::{Check, MainView};
use crate::mainview::trash::ConfirmSubject;
use koru_channel::ReleaseChannel;
use sha2::{Digest, Sha256};
use std::sync::mpsc;

const DASHBOARD: &str = "http://localhost:3000/en/dashboard/cloud-bots";
#[cfg(not(test))]
const CHECK: &str = "http://localhost:3000/api/cloud-bots/desktop";

#[derive(Default)]
pub(super) struct Sandbox {
    link: Option<Link>,
}
struct Link {
    owner: (u64, String),
    token: String,
}
fn hash(text: &str) -> String {
    format!("{:x}", Sha256::digest(text.as_bytes()))
}
impl Link {
    fn new(owner: (u64, String)) -> Self {
        let token = format!(
            "{}{}",
            uuid::Uuid::new_v4().simple(),
            uuid::Uuid::new_v4().simple()
        );
        Self { owner, token }
    }
    fn url(&self) -> String {
        let challenge = hash(&self.token);
        let binding = hash(&format!("{challenge}:{}", self.owner.1));
        format!("{DASHBOARD}?desktop={challenge}.{binding}")
    }
    fn checkout_url(&self, desktop: bool) -> String {
        let plan = if desktop { "desktop" } else { "light" };
        format!("{}&plan={plan}", self.url())
    }
}
impl Sandbox {
    pub(super) fn configured() -> Option<Self> {
        (cfg!(debug_assertions)
            && !cfg!(test)
            && ReleaseChannel::of_this_build() == ReleaseChannel::Internal
            && std::env::var("BOT_CHECKOUT_SANDBOX").as_deref() == Ok("1"))
        .then(Self::default)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::mainview) enum Prompt {
    Connect,
    Check,
    Choose,
    Preparing,
    Light,
    Desktop,
    Attention,
    Retry,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Pair,
    Dashboard,
    Status,
    Light,
    Desktop,
}
impl Prompt {
    fn dialog(self) -> koru_ui::Confirm {
        let (title, body, primary, alternate) = match self {
            Self::Connect => (
                "Connect to the Cloud Bots test",
                "Open the dashboard and connect this desktop for 15 minutes. Use the same Koru account in your browser. Your bots stay where they are.",
                "Open dashboard",
                None,
            ),
            Self::Check => (
                "Check your test plan",
                "After you connect your desktop and finish test checkout, check your plan here. No real computer will be started.",
                "Check plan",
                Some("Open dashboard"),
            ),
            Self::Choose => (
                "Choose a Cloud Bots test plan",
                "Cloud Light runs chats and Routines. Cloud Desktop adds a browser and a desktop you can control. Review monthly prices on the dashboard.",
                "View plans",
                Some("Check plan"),
            ),
            Self::Preparing => (
                "Preparing your test computer",
                "Subscription confirmed. Wait a few seconds, then check your plan again.",
                "Check plan",
                None,
            ),
            Self::Light => (
                "Test Cloud Light",
                "Test deployment without a browser. To try a desktop you can control, review the upgrade in the dashboard. Your bot won’t move.",
                "Test Light",
                Some("Review upgrade"),
            ),
            Self::Desktop => (
                "Test Cloud Desktop",
                "Check whether a simulated bot can start in Desktop or Light mode. This won’t move your bot or run its Routines.",
                "Test Desktop",
                Some("Test Light"),
            ),
            Self::Attention => (
                "Check your subscription",
                "Your test subscription needs attention. Open the dashboard to check payment or finish checkout.",
                "Open dashboard",
                Some("Check plan"),
            ),
            Self::Retry => (
                "Check again shortly",
                "Koru couldn’t confirm your test computer is ready yet. Check that the local test website is running.",
                "Check plan",
                Some("Open dashboard"),
            ),
        };
        let dialog =
            koru_ui::Confirm::asking(title, body, primary, "Cancel").declaring_no_default();
        if let Some(other) = alternate {
            dialog.with_alternative(other)
        } else {
            dialog
        }
    }
    fn action(self, alternative: bool) -> Option<Action> {
        match (self, alternative) {
            (Self::Connect, false) | (Self::Check | Self::Retry, true) => Some(Action::Pair),
            (Self::Connect | Self::Preparing, true) => None,
            (Self::Preparing, false) => Some(Action::Status),
            (Self::Choose | Self::Attention, false) | (Self::Light, true) => {
                Some(Action::Dashboard)
            }
            (Self::Check | Self::Retry, false) | (Self::Choose | Self::Attention, true) => {
                Some(Action::Status)
            }
            (Self::Light, false) | (Self::Desktop, true) => Some(Action::Light),
            (Self::Desktop, false) => Some(Action::Desktop),
        }
    }
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Reply {
    sandbox: bool,
    state: String,
}
#[derive(Debug, PartialEq, Eq)]
enum Outcome {
    Ask(Prompt),
    Message(&'static str),
}
fn decode(action: Action, reply: Reply) -> Outcome {
    use Outcome::{Ask, Message};
    if !reply.sandbox {
        return Ask(Prompt::Retry);
    }
    match (action, reply.state.as_str()) {
        (_, "unlinked") => Ask(Prompt::Connect),
        (Action::Status, "available") => Ask(Prompt::Choose),
        (Action::Status, "preparing") => Ask(Prompt::Preparing),
        (Action::Status, "checkout" | "attention") => Ask(Prompt::Attention),
        (Action::Status, "light") => Ask(Prompt::Light),
        (Action::Status, "desktop") => Ask(Prompt::Desktop),
        (Action::Light, "verified") => {
            Message("Cloud Light deployment test passed. Your bot hasn’t moved.")
        }
        (Action::Desktop, "verified") => {
            Message("Cloud Desktop deployment test passed. Your bot hasn’t moved.")
        }
        (Action::Light | Action::Desktop, "denied") => Ask(Prompt::Attention),
        _ => Ask(Prompt::Retry),
    }
}

pub(in crate::mainview) struct Pending {
    owner: (u64, String),
    result: mpsc::Receiver<Outcome>,
}
#[cfg(not(test))]
fn check(action: Action, token: &str) -> Option<Outcome> {
    use std::io::Read;
    let intent = match action {
        Action::Status => "status",
        Action::Light => "light",
        Action::Desktop => "desktop",
        _ => return None,
    };
    let client = reqwest::blocking::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(8))
        .build()
        .ok()?;
    let response = client
        .post(CHECK)
        .bearer_auth(token)
        .header("x-bot-test", intent)
        .send()
        .ok()?;
    if response.status() != reqwest::StatusCode::OK {
        return None;
    }
    let mut data = Vec::new();
    response.take(513).read_to_end(&mut data).ok()?;
    if data.len() > 512 {
        return None;
    }
    Some(decode(action, serde_json::from_slice(&data).ok()?))
}

impl MainView {
    pub(in crate::mainview) fn testing_bot_plans(&self) -> bool {
        self.cloud_watch.billing.is_some()
    }
    /// Open the plan review without creating a Bot or dismissing its draft.
    pub(in crate::mainview) fn open_draft_checkout(&mut self, desktop: bool) -> bool {
        let Some(owner) = self.move_account() else {
            return self.open_cloud_setup(Err("Sign in again to choose a Cloud Bots plan."));
        };
        let Some(sandbox) = self.cloud_watch.billing.as_mut() else {
            return false;
        };
        if sandbox.link.as_ref().is_none_or(|l| l.owner != owner) {
            sandbox.link = Some(Link::new(owner));
        }
        let url = sandbox.link.as_ref().unwrap().checkout_url(desktop);
        if koru_editor::browser::open(&url).is_err() {
            return self.open_cloud_setup(Err("Couldn’t open the test dashboard."));
        }
        true
    }
    fn show_plan_question(&mut self, prompt: Prompt) -> bool {
        self.confirm = Some((prompt.dialog(), ConfirmSubject::TestBotPlan(prompt)));
        true
    }
    pub(in crate::mainview) fn begin_plan_test(&mut self) -> bool {
        if self.confirm.is_some() || self.cloud_check.is_some() || !self.testing_bot_plans() {
            return false;
        }
        let Some(owner) = self.move_account() else {
            self.cloud_choice_signed_in();
            return true;
        };
        let sandbox = self.cloud_watch.billing.as_mut().unwrap();
        if sandbox.link.as_ref().is_some_and(|l| l.owner == owner) {
            return self.answer_plan_test(Prompt::Check, false);
        }
        sandbox.link = Some(Link::new(owner));
        self.show_plan_question(Prompt::Connect)
    }
    pub(in crate::mainview) fn answer_plan_test(
        &mut self,
        prompt: Prompt,
        alternative: bool,
    ) -> bool {
        let Some(action) = prompt.action(alternative) else {
            return false;
        };
        let Some(link) = self
            .cloud_watch
            .billing
            .as_ref()
            .and_then(|s| s.link.as_ref())
        else {
            return false;
        };
        if self.move_account().as_ref() != Some(&link.owner) || self.cloud_check.is_some() {
            return self.open_cloud_setup(Err("The account changed. Choose Move to cloud again."));
        }
        if matches!(action, Action::Pair | Action::Dashboard) {
            let url = if action == Action::Pair {
                link.url()
            } else {
                DASHBOARD.into()
            };
            if koru_editor::browser::open(&url).is_err() {
                return self.open_cloud_setup(Err("Couldn’t open the test dashboard."));
            }
            return self.show_plan_question(Prompt::Check);
        }
        let owner = link.owner.clone();
        let (send, result) = mpsc::sync_channel(1);
        #[cfg(not(test))]
        {
            let token = link.token.clone();
            let wake = self.agent.wake_proxy();
            if std::thread::Builder::new()
                .name("bot-plan".into())
                .spawn(move || {
                    let _ = send.send(check(action, &token).unwrap_or(Outcome::Ask(Prompt::Retry)));
                    if let Some(proxy) = wake {
                        let _ = proxy.send_event(koru_workspace_host::app::Wake::Store);
                    }
                })
                .is_err()
            {
                return self.show_plan_question(Prompt::Retry);
            }
        }
        #[cfg(test)]
        drop(send);
        self.cloud_check = Some(Check::Billing(Pending { owner, result }));
        true
    }
    pub(super) fn finish_plan_test(&mut self) -> bool {
        let Some(Check::Billing(pending)) = &self.cloud_check else {
            return false;
        };
        if self.move_account().as_ref() != Some(&pending.owner) {
            self.cloud_check = None;
            return true;
        }
        if self.confirm.is_some() {
            return false;
        }
        let outcome = match pending.result.try_recv() {
            Ok(outcome) => outcome,
            Err(mpsc::TryRecvError::Empty) => return false,
            Err(_) => Outcome::Ask(Prompt::Retry),
        };
        self.cloud_check = None;
        match outcome {
            Outcome::Ask(prompt) => self.show_plan_question(prompt),
            Outcome::Message(text) => self.open_cloud_setup(Err(text)),
        }
    }
}

#[cfg(test)]
mod tests;
