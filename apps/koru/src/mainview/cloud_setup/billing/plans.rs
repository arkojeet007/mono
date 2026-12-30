// SPDX-License-Identifier: MPL-2.0
//! Return navigation is local to the window that opened the website. The
//! callback only brings the user back. Placement still reads account-owned Pods.
use super::{ConfirmSubject, Link, MainView};
use koru_ai_core::bots::BotId;
use koru_oauth_loopback::{CallbackListener, WaitOptions};
use std::sync::mpsc;
use std::time::Duration;

pub(super) struct PodReturn {
    owner: (u64, String),
    workspace: koru_core::WorkspaceId,
    bot: Option<BotId>,
    simulated: bool,
    result: mpsc::Receiver<()>,
    _cancel_on_drop: mpsc::Sender<()>,
}
pub(in crate::mainview) fn checkout_origin() -> String {
    let configured = koru_env::value(koru_env::name::KORU_SUPPORT_URL);
    crate::website::origin_from(configured.as_deref()).unwrap_or_else(|| {
        if cfg!(debug_assertions) {
            "http://localhost:3000"
        } else {
            crate::website::DEFAULT_ORIGIN
        }
        .into()
    })
}
impl MainView {
    pub(in crate::mainview) fn offer_pod_plans(&mut self, bot: BotId) -> bool {
        self.confirm = Some((
            koru_ui::Confirm::asking(
                "Subscribe to a Koru Pod",
                "Run bots and routines even when your computer is off. One Pod can host multiple bots.",
                "Subscribe",
                "Cancel",
            )
            .with_alternative("View plans"),
            ConfirmSubject::ReviewPodPlans(bot),
        ));
        true
    }
    pub(in crate::mainview) fn open_pod_pricing(&mut self) -> bool {
        let origin = checkout_origin();
        self.ask_pane(koru_workspace_host::PaneRequest::OpenWebsite(
            crate::website::page_url(
                &origin,
                crate::format::lang(),
                crate::website::Page::Pricing,
            ),
        ));
        true
    }
    pub(in crate::mainview) fn open_pod_plans(&mut self, bot: Option<BotId>) -> bool {
        let (Some(owner), Some(workspace)) = (self.move_account(), self.current_workspace()) else {
            return self.open_cloud_setup(Err("Sign in again to choose a Cloud Pod."));
        };
        let Some(billing) = &mut self.cloud_watch.billing else {
            return false;
        };
        let origin = checkout_origin();
        let simulated = origin == "http://localhost:3000";
        let Ok(listener) = CallbackListener::bind("/pod-return") else {
            return self.open_cloud_setup(Err(
                "Couldn’t open the browser return connection. Try again.",
            ));
        };
        let state = uuid::Uuid::new_v4().simple().to_string();
        let mut url = format!(
            "{origin}/en/dashboard/cloud-bots/start?back={}.{state}",
            listener.local_addr().port()
        );
        if simulated {
            if billing.link.as_ref().is_none_or(|l| l.owner != owner) {
                billing.link = Some(Link::new(owner.clone()));
            }
            let link = billing.link.as_ref().unwrap();
            url.push_str("&desktop=");
            url.push_str(&link.challenge());
        }
        let (send, result) = mpsc::channel();
        let (cancel, cancelled) = mpsc::channel();
        let wake = self.agent.wake_proxy();
        let worker = std::thread::Builder::new().name("pod-checkout-return".into()).spawn(move || {
            let options = WaitOptions {
                expected_state: &state, timeout: Duration::from_secs(900),
                poll: koru_oauth_loopback::DEFAULT_POLL,
                max_request_bytes: koru_oauth_loopback::DEFAULT_MAX_REQUEST_BYTES,
                success_html: "<!doctype html><title>Koru Pods</title><p>You can return to Koru and close this tab.</p>",
                error_html: "<!doctype html><title>Koru Pods</title><p>Open Koru to continue.</p>",
            };
            if listener.wait(&options, &|| cancelled.try_recv() != Err(mpsc::TryRecvError::Empty)).is_ok() {
                let _ = send.send(());
            }
            drop(send);
            if let Some(wake) = wake { let _ = wake.send_event(koru_workspace_host::app::Wake::Store); }
        });
        if worker.is_err() {
            return self.open_cloud_setup(Err("Couldn’t open Pod plans. Try again."));
        }
        self.ask_pane(koru_workspace_host::PaneRequest::OpenWebsite(url));
        self.cloud_watch.billing.as_mut().unwrap().returning = Some(PodReturn {
            owner,
            workspace,
            bot,
            simulated,
            result,
            _cancel_on_drop: cancel,
        });
        true
    }
    pub(in crate::mainview) fn finish_pod_return(&mut self) -> bool {
        let Some(pending) = self
            .cloud_watch
            .billing
            .as_ref()
            .and_then(|b| b.returning.as_ref())
        else {
            return false;
        };
        let same_context = self.current_workspace() == Some(pending.workspace)
            && self.move_account().as_ref() == Some(&pending.owner);
        if same_context && (self.confirm.is_some() || self.cloud_check.is_some()) {
            return false;
        }
        let received = pending.result.try_recv();
        if same_context && received == Err(mpsc::TryRecvError::Empty) {
            return false;
        }
        let pending = self
            .cloud_watch
            .billing
            .as_mut()
            .unwrap()
            .returning
            .take()
            .unwrap();
        if !same_context || received.is_err() {
            return false;
        }
        self.ask_window(koru_window::WindowRequest::Focus);
        if pending.simulated {
            self.open_cloud_setup(Err("Back in Koru. Your bot is still on this device."))
        } else if let Some(bot) = pending.bot {
            self.choose_bot_roster_action(Some(bot), crate::mainview::MenuAction::RouteGrokChat)
        } else {
            self.open_cloud_setup(Err(
                "Back in Koru. Finish creating your bot to choose its Pod.",
            ))
        }
    }
}
