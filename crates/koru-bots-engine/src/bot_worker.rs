// SPDX-License-Identifier: MPL-2.0

//! The worker dials the engine. Its bootstrap grants one registration of one
//! incarnation; the resulting connection, not a reusable bearer, is authority.

use crate::{Error, bot_database::BotDatabase};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::Duration;
use uuid::Uuid;
#[cfg(feature = "provider-runtime")]
pub(crate) mod runtime;

pub(crate) const VERSION: u8 = 1;
pub(crate) const TIMEOUT: Duration = Duration::from_secs(3);

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Bootstrap {
    pub bot: Uuid,
    pub incarnation: Uuid,
    pub root: PathBuf,
    pub segment: String,
    pub capability: String,
}
impl std::fmt::Debug for Bootstrap {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BotBootstrap").finish_non_exhaustive()
    }
}

#[derive(Serialize, Deserialize)]
pub(crate) struct Registration {
    pub bot: Uuid,
    pub incarnation: Uuid,
    pub capability: String,
}
#[derive(Serialize, Deserialize)]
pub(crate) enum Reply {
    Registered,
    Control(crate::carrier::Reply),
    Stop,
    Refused,
}

pub fn endpoint(root: &Path, segment: &str) -> Result<koru_ipc::Endpoint, Error> {
    koru_ipc::Endpoint::for_service_channel_root(koru_ipc::BOT_WORKERS, segment, root)
        .map_err(|_| Error::EngineUnavailable)
}

pub fn run_supervised(bot: Uuid) -> Result<(), Error> {
    run_supervised_logged(bot, |_| ())
}

/// [`run_supervised`], with `logging` started once the bootstrap names the
/// root, and held for the worker's life (2026-11-25: "Add logs where it
/// make sense to debug issues with starting sessions or resuming"). The
/// caller chooses the file: logging is an executable's choice, not this
/// library's.
pub fn run_supervised_logged<G>(bot: Uuid, logging: impl FnOnce(&Path) -> G) -> Result<(), Error> {
    registered(bot, logging, None, false)
}

/// Run the lifecycle probe unless the isolated image requested a connected
/// worker. Only an enrolled Bot may enter the restricted session pool.
#[cfg(all(target_os = "linux", feature = "guest-qualification"))]
pub fn run_offline_probe(bot: Uuid, probe: fn(Uuid)) -> Result<(), Error> {
    let lock = std::fs::File::open("/run/qualification/worker.lock")
        .map_err(|_| Error::EngineUnavailable)?;
    lock.try_lock().map_err(|_| Error::EngineUnavailable)?;
    if std::path::Path::new("/etc/koru-connected").exists() {
        if bot != connected_bot()? {
            return Err(Error::Unauthenticated);
        }
        registered(bot, |_| (), None, true)
    } else {
        registered(bot, |_| (), Some(probe), false)
    }
}

#[cfg(all(target_os = "linux", feature = "guest-qualification"))]
pub(crate) fn connected_bot() -> Result<Uuid, Error> {
    use std::fs;
    let bot: Uuid = fs::read_to_string("/bot-id")
        .map_err(|_| Error::Unauthenticated)?
        .trim()
        .parse()
        .map_err(|_| Error::Unauthenticated)?;
    if !cfg!(feature = "provider-runtime")
        || bot.is_nil()
        || fs::read_to_string("/proc/self/cgroup").as_deref().ok() != Some("0::/fixture/trusted\n")
        || fs::read_to_string("/run/qualification/enrolled").ok() != Some(bot.to_string())
    {
        return Err(Error::Unauthenticated);
    }
    Ok(bot)
}

fn registered<G>(
    bot: Uuid,
    logging: impl FnOnce(&Path) -> G,
    probe: Option<fn(Uuid)>,
    connected: bool,
) -> Result<(), Error> {
    let mut input = std::io::stdin();
    let bytes =
        koru_agent_worker::read_bootstrap_line(&mut input).map_err(|_| Error::InvalidRequest)?;
    let bootstrap: Bootstrap = serde_json::from_slice(&bytes).map_err(|_| Error::InvalidRequest)?;
    if (connected && bootstrap.root != Path::new("/data/proof"))
        || bot.is_nil()
        || bootstrap.bot != bot
        || bootstrap.incarnation.is_nil()
        || !bootstrap.root.is_absolute()
        || bootstrap.segment != koru_channel::segment()
        || bootstrap.capability.len() != 64
        || !bootstrap.capability.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return Err(Error::InvalidRequest);
    }
    let _logging = logging(&bootstrap.root);
    tracing::info!(
        target: "koru::bots",
        event = "bot_worker.started",
        %bot,
        incarnation = %bootstrap.incarnation,
        pid = std::process::id(),
    );
    let parent_alive = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
    let alive = parent_alive.clone();
    koru_agent_worker::ParentPipe::new(input)
        .watch("koru-bot parent", move || {
            alive.store(false, std::sync::atomic::Ordering::Release);
        })
        .map_err(|_| Error::EngineUnavailable)?;
    let mut stream =
        koru_ipc::connect_timed(&endpoint(&bootstrap.root, &bootstrap.segment)?, TIMEOUT)
            .map_err(|_| Error::EngineUnavailable)?;
    koru_ipc::set_timeouts(&stream, Some(TIMEOUT));
    koru_ipc::frame::write_frame(
        &mut stream,
        VERSION,
        &Registration {
            bot,
            incarnation: bootstrap.incarnation,
            capability: bootstrap.capability.clone(),
        },
    )
    .map_err(|_| Error::EngineUnavailable)?;
    let (version, reply) = koru_ipc::frame::read_frame::<_, Reply>(&mut stream)
        .map_err(|_| Error::EngineUnavailable)?;
    if version != VERSION || !matches!(reply, Reply::Registered) {
        return Err(Error::Unauthenticated);
    }
    let database = BotDatabase::open(&bootstrap.root, bot)?;
    if let Some(probe) = probe {
        std::thread::Builder::new()
            .name("guest probe".into())
            .spawn(move || probe(bootstrap.incarnation))
            .map_err(|_| Error::EngineUnavailable)?;
    }
    #[cfg(feature = "provider-runtime")]
    if probe.is_none() {
        return runtime::run(stream, bootstrap, database, parent_alive, connected);
    }
    {
        let _database = database;
        while parent_alive.load(std::sync::atomic::Ordering::Acquire) {
            // Non-active builds support the existing lifecycle proof only. They
            // cannot start a provider; production active builds use the pool above.
            koru_ipc::frame::write_frame(&mut stream, VERSION, &crate::carrier::Command::Poll)
                .map_err(|_| Error::EngineUnavailable)?;
            let (version, reply) = koru_ipc::frame::read_frame::<_, Reply>(&mut stream)
                .map_err(|_| Error::EngineUnavailable)?;
            if version != VERSION {
                return Err(Error::InvalidRequest);
            }
            match reply {
                Reply::Control(crate::carrier::Reply::Work { starts, stops })
                    if starts.is_empty() && stops.is_empty() => {}
                Reply::Stop => return Ok(()),
                _ => return Err(Error::Unauthenticated),
            }
            std::thread::sleep(Duration::from_millis(250));
        }
        Ok(())
    }
}
