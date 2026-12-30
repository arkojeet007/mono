// SPDX-License-Identifier: MPL-2.0
//! Placement hints for the Windows preview. The operator owns the association
//! between a Bot, its computer and its one-use viewer endpoint. Never select
//! an arbitrary ticket from the directory or carry its credentials into UI state.

use koru_agent_accounts::cloud_routes::{Host, Route, compatible, handoffs_dir, state_dir};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use uuid::Uuid;

/// Explicit root from `--root` or an absolute `KORU_ROOT` env var.
pub(crate) fn explicit_root() -> Option<PathBuf> {
    koru_workspace_host::cli::root_from_args().or_else(|| {
        koru_env::value(koru_env::name::KORU_ROOT)
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
    })
}

/// Active Koru data root for this process, falling back to the installed
/// channel root when launched without `--root` or `KORU_ROOT`.
pub(crate) fn active_root() -> Option<PathBuf> {
    explicit_root().or_else(koru_channel::channel_root)
}

/// Propagate an explicit `--root` / `KORU_ROOT` to `koru-bot-session.exe`
/// so isolated roots talk to the matching `koru-agent` and `state_dir`.
#[cfg_attr(test, allow(dead_code))]
pub(crate) fn apply_bot_session_env(cmd: &mut std::process::Command) {
    if let Some(root) = explicit_root() {
        cmd.env(koru_env::name::KORU_ROOT, root);
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Stamp {
    light: bool,
    return_ready: bool,
    revision: blake3::Hash,
    route: Route,
    treg: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    // A successful setup acknowledgement can precede the directory event.
    // Setup still rescans before any viewer or return helper is invoked.
    Acknowledged,
    Starting(Route),
    Held,
    Active(Stamp),
}

#[derive(Default, Clone, PartialEq, Eq)]
pub(crate) struct Routes {
    pool: bool,
    light_available: bool,
    bots: BTreeMap<Uuid, State>,
    disconnected: BTreeSet<Uuid>,
    rejoining: BTreeSet<Uuid>,
    // Display only. These names cannot authorize a move or reconnect.
    pod_account: Option<(u64, Uuid)>,
    pod_names: BTreeMap<Uuid, String>,
    pods: Vec<koru_agent_wire::BotPod>,
    // The first item can change even if a new run replaces a cleared one
    // between two reads, leaving the same total.
    pub(crate) pod_reviews: BTreeMap<Uuid, (u64, Option<Uuid>)>,
    host: Host,
    // Discovery only. The companion verifies the operator selection and
    // its pin. Selection alone never marks a Bot as placed.
    pilots: BTreeSet<Uuid>,
    ambiguous_pilot: bool,
}

impl Routes {
    fn observe(&mut self, bot: Uuid, bytes: &[u8]) {
        if let Some(existing) = self.bots.get_mut(&bot) {
            // A case-sensitive directory can contain aliases of the same
            // UUID. Neither one is authoritative, regardless of scan order.
            *existing = State::Held;
            return;
        }
        if self.host == Host::Shared
            && let Some(route) = Route::starting(bot, bytes)
        {
            self.bots.insert(bot, State::Starting(route));
            return;
        }
        #[derive(serde::Deserialize)]
        struct Ticket<'a> {
            #[serde(default)]
            light: bool,
            #[serde(default, rename = "state")]
            state: Option<serde_json::Value>,
            bot: Uuid,
            owner: Uuid,
            thread: Uuid,
            key: &'a str,
            port: u16,
            #[serde(default)]
            remote: bool,
            #[serde(default)]
            treg: bool,
        }
        let stamp = serde_json::from_slice::<Ticket>(bytes)
            .ok()
            .filter(|t| {
                bytes.len() <= 2048
                    && t.state.is_none()
                    && t.bot == bot
                    && !bot.is_nil()
                    && !t.owner.is_nil()
                    && !t.thread.is_nil()
                    && t.port != 0
                    && t.remote == t.key.starts_with("a3700001")
                    && t.key.len() == 64
                    && t.key
                        .bytes()
                        .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
            })
            .map(|t| Stamp {
                light: t.light,
                return_ready: false,
                revision: blake3::hash(bytes),
                route: Route {
                    bot,
                    listener: *blake3::hash(t.key.as_bytes()).as_bytes(),
                    owner: t.owner,
                    thread: t.thread,
                    port: t.port,
                    remote: t.remote,
                    paired: t.key.starts_with("b11a0001"),
                },
                treg: t.treg,
            });
        self.bots
            .insert(bot, stamp.map_or(State::Held, State::Active));
    }

    // Called from the directory watcher, the setup worker and the standalone
    // viewer's startup, never on a live window's event thread.
    pub(crate) fn read() -> std::io::Result<Self> {
        let root = active_root().ok_or(std::io::ErrorKind::NotFound)?;
        Self::read_in_root(&root)
    }

    pub(crate) fn read_in_root(root: &std::path::Path) -> std::io::Result<Self> {
        use std::{fs, io::Read};
        let dir = state_dir(root);
        let host = Host::read_or_pool(&dir)?;
        let mut routes = Self {
            pool: host == Host::Pool,
            light_available: host == Host::Pool || dir.join("agent37.light").is_file(),
            host: if host == Host::Pool {
                Host::Shared
            } else {
                host
            },
            ..Self::default()
        };
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(routes),
            Err(err) => return Err(err),
        };
        let handoffs = handoffs_dir(root);
        for entry in entries {
            let entry = entry?;
            let name = entry.file_name();
            if let Some(bot) = name.to_str().and_then(pilot_id) {
                if !routes.pilots.insert(bot) || bot.is_nil() || !entry.file_type()?.is_file() {
                    routes.ambiguous_pilot = true;
                }
                continue;
            }
            let Some(bot) = name.to_str().and_then(ticket_id) else {
                continue;
            };
            let mut bytes = Vec::new();
            if fs::File::open(entry.path())
                .and_then(|f| f.take(2049).read_to_end(&mut bytes))
                .is_err()
            {
                bytes.clear();
            }
            routes.observe(bot, &bytes);
            if routes.pool
                && let Some(State::Active(stamp)) = routes.bots.get_mut(&bot)
                && stamp.route.remote
                && !stamp.route.paired
            {
                let path = handoffs.join(format!("{bot}.json"));
                let mut receipt = Vec::new();
                if fs::File::open(&path)
                    .and_then(|f| f.take(4097).read_to_end(&mut receipt))
                    .is_ok()
                    && closed_for(&receipt, &bytes, &stamp.route)
                    && path.with_extension("pending").is_file()
                {
                    stamp.return_ready = true;
                }
            }
        }
        Ok(routes)
    }

    pub(crate) fn changed(&self, next: &Self) -> BTreeSet<Uuid> {
        self.bots
            .keys()
            .chain(next.bots.keys())
            .filter(|id| {
                self.bots.get(id) != next.bots.get(id)
                    || self.pod_reviews.get(id) != next.pod_reviews.get(id)
                    || self.disconnected.contains(id) != next.disconnected.contains(id)
            })
            .copied()
            .collect()
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.bots.is_empty()
    }
    pub(crate) fn ids(&self) -> impl Iterator<Item = Uuid> + Clone + '_ {
        self.bots.keys().copied()
    }
    pub(crate) fn contains(&self, bot: Uuid) -> bool {
        self.bots.contains_key(&bot)
    }
    pub(crate) fn needs_rejoin(&self, bot: Uuid) -> bool {
        self.pool
            && !self.return_ready(bot)
            && self.disconnected(bot)
            && matches!(self.bots.get(&bot),Some(State::Active(s)) if s.route.remote && !s.route.paired)
    }

    pub(crate) fn disconnected(&self, bot: Uuid) -> bool {
        self.disconnected.contains(&bot)
    }

    pub(crate) fn set_rejoining(&mut self, attempts: impl Iterator<Item = Uuid>) {
        self.rejoining = attempts.collect();
    }

    pub(crate) fn reconnecting(&self, bot: Uuid) -> bool {
        self.rejoining.contains(&bot) && self.needs_rejoin(bot)
    }

    // A missing listener proves the local carrier is gone. A present one
    // never authorizes requests or establishes that the guest is healthy.
    // Keep counting the reservation until the operator confirms shutdown.
    fn observe_listeners(&mut self, ports: &BTreeSet<u16>) {
        self.disconnected = self
            .bots
            .iter()
            .filter_map(|(&id, state)| {
                let State::Active(stamp) = state else {
                    return None;
                };
                (stamp.return_ready || !ports.contains(&stamp.route.port)).then_some(id)
            })
            .collect();
    }

    pub(crate) fn refresh_listeners(&mut self) {
        if self.bots.values().any(|s| matches!(s, State::Active(_)))
            && let Some(ports) = loopback_listeners()
        {
            self.observe_listeners(&ports);
        }
    }
    pub(crate) fn treg(&self, bot: Uuid) -> bool {
        matches!(self.bots.get(&bot), Some(State::Active(s)) if s.treg)
    }

    pub(crate) fn needs_retry(&self) -> bool {
        self.bots.values().any(|s| matches!(s, State::Held))
    }

    pub(crate) fn awaiting_stamp(&self, bot: Uuid) -> bool {
        matches!(self.bots.get(&bot), Some(State::Acknowledged))
    }

    pub(crate) fn mark(&mut self, bot: Uuid, placed: bool) {
        if placed {
            self.bots.entry(bot).or_insert(State::Acknowledged);
        } else {
            self.bots.remove(&bot);
            self.disconnected.remove(&bot);
            self.rejoining.remove(&bot);
        }
    }

    pub(crate) fn selected(&self, bot: Uuid) -> bool {
        !self.ambiguous_pilot && self.pilots.len() == 1 && self.pilots.contains(&bot)
    }

    fn remote_limit(&self) -> usize {
        if self.account_pod() {
            Host::Pool.remote_limit()
        } else {
            self.host.remote_limit()
        }
    }

    fn active(&self) -> Option<Vec<Route>> {
        if (!self.account_pod() && self.bots.len() > koru_agent_accounts::cloud_routes::MAX_ROUTES)
            || self.ambiguous_pilot
            || self.pilots.len() > 1
        {
            return None;
        }
        let mut routes = Vec::with_capacity(self.bots.len());
        for state in self.bots.values() {
            routes.push(match state {
                State::Active(stamp) => stamp.route,
                State::Starting(route) => *route,
                _ => return None,
            });
        }
        let remote_limit = if let Some(id) = self.pilots.first() {
            if matches!(self.host, Host::Invalid | Host::Shared)
                || routes.iter().any(|r| r.remote != (r.bot == *id))
            {
                return None;
            }
            1
        } else {
            self.remote_limit()
        };
        compatible(&routes, remote_limit).then_some(routes)
    }

    pub(crate) fn account_pod(&self) -> bool {
        self.pool && self.hosted_prefix() == Some("s1")
    }

    pub(crate) fn signed_in_account(
        account: &koru_agent_wire::AccountState,
    ) -> Option<(u64, Uuid)> {
        if account.stage != koru_agent_wire::AccountStage::SignedIn {
            return None;
        }
        let id = Uuid::parse_str(account.active_account_id.as_deref()?).ok()?;
        Some((account.active_scope, id))
    }

    // Ticket owner is the Bot's local user scope. Only the signed-in inventory
    // ties a Bot ID to a cloud account and its current Pod.
    pub(crate) fn account_placements(&self) -> BTreeMap<Uuid, blake3::Hash> {
        self.bots
            .iter()
            .filter_map(|(&bot, state)| {
                let State::Active(s) = state else { return None };
                (self.account_pod() && s.route.remote && !s.route.paired && !s.return_ready)
                    .then_some((bot, s.revision))
            })
            .collect()
    }

    pub(crate) fn pod_queue(
        &self,
        bot: Uuid,
        account: &koru_agent_wire::AccountState,
    ) -> Option<bool> {
        let State::Active(s) = self.bots.get(&bot)? else {
            return None;
        };
        if !self.account_pod() || !s.route.remote || s.route.paired || s.return_ready {
            return None;
        }
        Some(
            self.pod_name(bot, account).is_some()
                && self
                    .pod_reviews
                    .get(&bot)
                    .is_some_and(|(count, _)| *count > 0),
        )
    }

    pub(crate) fn set_pod_names(
        &mut self,
        account: Option<(u64, Uuid)>,
        names: BTreeMap<Uuid, String>,
    ) {
        self.pod_account = account;
        self.pod_names = names;
    }

    pub(crate) fn set_pods(
        &mut self,
        account: Option<(u64, Uuid)>,
        pods: Vec<koru_agent_wire::BotPod>,
    ) {
        self.pod_account = account;
        self.pods = pods;
    }

    /// Apply a confirmed Pod rename immediately to cached inventory and bot
    /// display names before the next background `PodNames` refresh arrives.
    pub(crate) fn rename_pod(&mut self, pod_id: &str, name: &str) -> bool {
        let mut updated = false;
        for pod in &mut self.pods {
            if pod.id == pod_id {
                if pod.name != name {
                    pod.name = name.to_owned();
                    updated = true;
                }
                for raw in &pod.bots {
                    if let Ok(bot) = Uuid::parse_str(raw)
                        && self.pod_names.get(&bot).map(String::as_str) != Some(name)
                    {
                        self.pod_names.insert(bot, name.to_owned());
                        updated = true;
                    }
                }
            }
        }
        updated
    }

    pub(crate) fn pods(
        &self,
        account: &koru_agent_wire::AccountState,
    ) -> &[koru_agent_wire::BotPod] {
        if Self::signed_in_account(account).is_some_and(|owner| Some(owner) == self.pod_account) {
            &self.pods
        } else {
            &[]
        }
    }

    #[cfg(test)]
    pub(crate) fn set_pods_for_test(
        &mut self,
        account: &koru_agent_wire::AccountState,
        pods: Vec<koru_agent_wire::BotPod>,
    ) {
        let owner = Self::signed_in_account(account);
        let mut names = BTreeMap::new();
        for pod in &pods {
            for bot in &pod.bots {
                if let Ok(id) = Uuid::parse_str(bot) {
                    names.insert(id, pod.name.clone());
                }
            }
        }
        self.pod_account = owner;
        self.pod_names = names;
        self.pods = pods;
    }

    pub(crate) fn pod_name(
        &self,
        bot: Uuid,
        account: &koru_agent_wire::AccountState,
    ) -> Option<&str> {
        let State::Active(s) = self.bots.get(&bot)? else {
            return None;
        };
        if !self.account_pod()
            || !s.route.remote
            || s.route.paired
            || s.return_ready
            || Some(Self::signed_in_account(account)?) != self.pod_account
        {
            return None;
        }
        self.pod_names.get(&bot).map(String::as_str)
    }

    /// Older local tickets do not have a verified display name.
    pub(crate) const ACCOUNT_POD: &'static str = "Koru Pod · Full VM";

    pub(crate) fn location(&self, bot: Uuid) -> (&'static str, &'static str) {
        self.location_label(bot, None)
    }

    pub(crate) fn location_label(
        &self,
        bot: Uuid,
        compact: Option<koru_i18n::Lang>,
    ) -> (&'static str, &'static str) {
        use super::words::{self, word};
        let Some(State::Active(stamp)) = self.bots.get(&bot) else {
            return (
                word(&words::LOCATION),
                if self.contains(bot) {
                    word(&words::CHECK)
                } else {
                    koru_i18n::t(
                        crate::format::lang(),
                        koru_i18n::Key::ScheduleNavigatorThisDevice,
                    )
                },
            );
        };
        let name = if !stamp.route.remote {
            word(&words::LOCAL_VM)
        } else if self.account_pod() {
            Self::ACCOUNT_POD
        } else {
            word(&words::REMOTE)
        };
        let status = if self.return_ready(bot) {
            word(&words::RETURN_READY)
        } else if self.reconnecting(bot) {
            word(&words::RECONNECTING)
        } else if self.disconnected(bot) {
            word(&words::DISCONNECTED)
        } else if let Some(lang) = compact {
            use koru_i18n::Key;
            koru_i18n::t(
                lang,
                if stamp.light {
                    Key::BotProfileLight
                } else {
                    Key::BotProfileDesktop
                },
            )
        } else if stamp.light {
            word(&words::RUNNING_LIGHT)
        } else {
            word(&words::RUNNING_DESKTOP)
        };
        (name, status)
    }

    pub(crate) fn hosted_prefix(&self) -> Option<&'static str> {
        if !self.pilots.is_empty() {
            return None;
        }
        match self.host {
            Host::Single => Some("a1"),
            Host::Shared => Some("s1"),
            _ => None,
        }
    }

    // m1 is the explicit local VM choice, or a preselected single pilot.
    // A stale dialog cannot silently switch between shared and single mode.
    pub(crate) fn allows_move(&self, bot: Uuid, target: &str) -> bool {
        self.allows_move_on(bot, target, koru_channel::ReleaseChannel::of_this_build())
    }

    fn allows_move_on(
        &self,
        bot: Uuid,
        target: &str,
        channel: koru_channel::ReleaseChannel,
    ) -> bool {
        if bot.is_nil() || self.contains(bot) || self.host == Host::Invalid {
            return false;
        }
        let Some(routes) = self.active() else {
            return false;
        };
        if routes.iter().any(|r| r.paired) {
            return false;
        }
        let remote = routes.iter().filter(|r| r.remote).count();
        match target {
            "m1" if self.selected(bot) => remote == 0,
            // Check the binary's channel both when offering a destination
            // and when admitting it after confirmation, even on a full host.
            "m1" => {
                channel == koru_channel::ReleaseChannel::Internal
                    && (routes.is_empty() || (self.host == Host::Shared && remote == routes.len()))
            }
            other => self.hosted_prefix() == Some(other) && remote < self.remote_limit(),
        }
    }

    pub(crate) fn can_move(&self, bot: Uuid) -> bool {
        // A separate development VM action cannot make a full cloud host available.
        match self.hosted_prefix() {
            Some(prefix) if !self.selected(bot) => self.allows_move(bot, prefix),
            _ => self.allows_move(bot, "m1"),
        }
    }

    pub(crate) fn allows_shared(&self, bot: Uuid, unobserved: usize) -> bool {
        self.allows_move(bot, "s1")
            && self
                .bots
                .values()
                .filter(|s| {
                    matches!(
                        s,
                        State::Starting(_)
                            | State::Active(Stamp {
                                route: Route { remote: true, .. },
                                ..
                            })
                    )
                })
                .count()
                + unobserved
                < self.remote_limit()
    }

    pub(crate) fn accepts_identity(&self, owner: Uuid, thread: Uuid) -> bool {
        !owner.is_nil()
            && !thread.is_nil()
            && self.active().is_some_and(|routes| {
                routes
                    .iter()
                    .all(|r| r.owner == owner && r.thread != thread)
            })
    }

    pub(crate) fn supports_light(&self) -> bool {
        self.host == Host::Shared && self.light_available
    }

    pub(crate) fn desktop_full(&self) -> bool {
        self.bots
            .values()
            .filter(|s| matches!(s, State::Active(stamp) if stamp.route.remote && !stamp.light))
            .count()
            >= koru_agent_accounts::cloud_routes::SHARED_DESKTOPS
    }

    pub(crate) fn light(&self, bot: Uuid) -> bool {
        matches!(self.bots.get(&bot), Some(State::Active(s)) if s.light)
    }

    pub(crate) fn switch_target(&self, bot: Uuid) -> Option<bool> {
        // Mode changes require a new capacity decision from the pool.
        if self.pool {
            return None;
        }
        let State::Active(stamp) = self.bots.get(&bot)? else {
            return None;
        };
        (self.supports_light() && stamp.route.remote && !stamp.route.paired).then_some(!stamp.light)
    }

    pub(crate) fn can_switch(&self, bot: Uuid, light: bool) -> bool {
        self.switch_target(bot) == Some(light)
            && self.reachable(bot)
            && (light || !self.desktop_full())
    }

    pub(crate) fn can_view(&self, bot: Uuid) -> bool {
        !self.light(bot) && self.reachable(bot)
    }

    pub(crate) fn preview(&self, bot: Uuid) -> Option<(Route, blake3::Hash)> {
        match self.bots.get(&bot)? {
            State::Active(s) if !s.route.paired && self.can_view(bot) => {
                Some((s.route, s.revision))
            }
            _ => None,
        }
    }

    pub(crate) fn reachable(&self, bot: Uuid) -> bool {
        if self.disconnected(bot) || self.return_ready(bot) {
            return false;
        }
        match self.bots.get(&bot) {
            Some(State::Acknowledged) => self.bots.len() == 1,
            Some(State::Active(_)) => self.active().is_some(),
            _ => false,
        }
    }

    pub(crate) fn return_ready(&self, bot: Uuid) -> bool {
        self.account_pod()
            && matches!(self.bots.get(&bot), Some(State::Active(s))
                if s.return_ready && s.route.remote && !s.route.paired)
    }

    // The offline paired computer is retired by its operator as a unit.
    // Never hand either Bot to a legacy singleton return helper.
    pub(crate) fn can_return(&self, bot: Uuid) -> bool {
        (self.reachable(bot) || (self.return_ready(bot) && self.active().is_some()))
            && !matches!(self.bots.get(&bot), Some(State::Active(s)) if s.route.paired)
    }

    pub(crate) fn legacy_viewer_allowed(&self) -> bool {
        self.bots.len() <= 1
            && self
                .bots
                .values()
                .all(|s| matches!(s, State::Active(t) if !t.route.paired && !t.route.remote))
    }
}

// A UI hint only. The companion verifies the exact closed receipt and
// export again under the placement locks before committing local ownership.
fn closed_for(receipt: &[u8], ticket: &[u8], route: &Route) -> bool {
    use sha2::{Digest, Sha256};
    #[derive(serde::Deserialize)]
    struct Receipt {
        phase: String,
        scope: (Uuid, Uuid, Uuid, String),
        ticket: String,
        transfer: Uuid,
    }
    let Ok(r) = serde_json::from_slice::<Receipt>(receipt) else {
        return false;
    };
    if receipt.len() > 4096
        || r.phase != "closed"
        || r.transfer.is_nil()
        || r.scope.0 != route.owner
        || r.scope.2 != route.bot
        || r.scope.1.is_nil()
    {
        return false;
    }
    let Ok(mut value) = serde_json::from_slice::<serde_json::Value>(ticket) else {
        return false;
    };
    value.sort_all_objects();
    serde_json::to_vec(&value)
        .is_ok_and(|bytes| bytes.is_ascii() && format!("{:x}", Sha256::digest(&bytes)) == r.ticket)
}

// Inspect the OS listener table on the existing placement worker. No
// connection attempts, directory polling or network activity on a timer.
fn loopback_listeners() -> Option<BTreeSet<u16>> {
    use windows::Win32::Foundation::ERROR_INSUFFICIENT_BUFFER;
    use windows::Win32::NetworkManagement::IpHelper::{
        GetTcpTable2, MIB_TCP_STATE_LISTEN, MIB_TCPROW2, MIB_TCPTABLE2,
    };
    let mut size = 0;
    // SAFETY: the first call only queries the required buffer length.
    if unsafe { GetTcpTable2(None, &mut size, false) } != ERROR_INSUFFICIENT_BUFFER.0 {
        return None;
    }
    for _ in 0..3 {
        let bytes = size as usize;
        if !(size_of::<MIB_TCPTABLE2>()..=16 * 1024 * 1024).contains(&bytes) {
            return None;
        }
        let mut buf = vec![0u32; bytes.div_ceil(size_of::<u32>())];
        const { assert!(align_of::<MIB_TCPTABLE2>() <= align_of::<u32>()) };
        let ptr = buf.as_mut_ptr().cast::<MIB_TCPTABLE2>();
        // SAFETY: aligned buffer covers size bytes. Retry if the table grew.
        let result = unsafe { GetTcpTable2(Some(ptr), &mut size, false) };
        if result == ERROR_INSUFFICIENT_BUFFER.0 {
            continue;
        }
        if result != 0 {
            return None;
        }
        let offset = std::mem::offset_of!(MIB_TCPTABLE2, table);
        let count = buf[0] as usize;
        if count > (bytes - offset) / size_of::<MIB_TCPROW2>() {
            return None;
        }
        // SAFETY: the variable-length array fits in buf by the check above.
        let rows = unsafe {
            std::slice::from_raw_parts(buf.as_ptr().byte_add(offset).cast::<MIB_TCPROW2>(), count)
        };
        return Some(
            rows.iter()
                .filter(|r| {
                    r.dwState == MIB_TCP_STATE_LISTEN.0 as u32
                        && r.dwLocalAddr.to_ne_bytes() == [127, 0, 0, 1]
                })
                .map(|r| u16::from_be(r.dwLocalPort as u16))
                .collect(),
        );
    }
    None
}

fn ticket_id(name: &str) -> Option<Uuid> {
    if name.len() != 40
        || !name.is_ascii()
        || !name[..3].eq_ignore_ascii_case("vm-")
        || !name[35..].eq_ignore_ascii_case(".json")
    {
        return None;
    }
    Uuid::parse_str(&name[3..35]).ok()
}

fn pilot_id(name: &str) -> Option<Uuid> {
    if name.len() != 41
        || !name.is_ascii()
        || !name[..3].eq_ignore_ascii_case("vm-")
        || !name[35..].eq_ignore_ascii_case(".pilot")
    {
        return None;
    }
    Uuid::parse_str(&name[3..35]).ok()
}

#[cfg(test)]
mod tests;
