// SPDX-License-Identifier: MPL-2.0
//! One registered IPC owner and a provider pool. Blocking discovery, context,
//! provider and tool calls run on session/door threads, never this pump.
mod client;
mod paths;
mod ports;
#[cfg(all(windows, feature = "cloud-bot-preview"))]
pub(crate) mod preview;
use super::*;
use crate::{
    capacity::Reservation,
    carrier::{Command, LaunchAccount, LaunchProvenance, Reply as ControlReply},
    configuration::SetupFailure,
    door, sessions,
};
use koru_session_runtime::providers::{
    ManagedProvider, ManagedProviderFactory, ManagedProviderRegistry, ManagedProviderRequest,
    ProviderDiagnostic, ProviderFailure, ProviderStage, builtin_providers_with_accounts,
};
use std::{
    collections::BTreeMap,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::Instant,
};

struct Factory {
    registry: Arc<ManagedProviderRegistry>,
    port: Arc<ports::Port>,
    root: std::path::PathBuf,
    bot: Uuid,
}
impl ManagedProviderFactory for Factory {
    fn create(
        &self,
        mut request: ManagedProviderRequest,
    ) -> Result<ManagedProvider, ProviderFailure> {
        let failed = || {
            ProviderFailure::new(
                koru_session_protocol::ErrorCode::ProviderFailed,
                ProviderStage::Discovery,
                ProviderDiagnostic::Io,
            )
        };
        // This creation edge runs inside the pool's session thread. Verify
        // every managed parent before creating a child; never follow a
        // junction out of the Bot's tree while recursively creating cwd.
        request.working_directory = if let Some(workspace) =
            self.port.limited_workspace().map_err(|_| failed())?
        {
            // Derive the managed path only from this reservation's live
            // context. A selected path must still pass the root guard.
            crate::folders::limited(&crate::folders::Native, &self.root, self.bot, workspace)
        } else if request.working_directory == crate::folders::managed_path(&self.root, self.bot) {
            crate::folders::managed(
                &crate::folders::Native,
                &self.root,
                self.bot,
                crate::folders::Purpose::Run,
            )
        } else {
            let bound = crate::folders::selected(
                &crate::folders::Native,
                &request.working_directory,
                std::slice::from_ref(&self.root),
            )
            .map_err(|_| failed())?;
            if bound != request.working_directory {
                return Err(failed());
            }
            Ok(bound)
        }
        .map_err(|_| failed())?;
        let registration = self
            .registry
            .registration(&request.provider)
            .ok_or_else(failed)?;
        request.executable = koru_session_profiles::resolve_executable(registration.executable)
            .ok_or_else(failed)?
            .into_os_string();
        self.registry.create(request)
    }
}
struct Entry {
    reservation: Reservation,
    port: Option<Arc<ports::Port>>,
    provenance: Option<LaunchProvenance>,
    finished: Option<(Option<SetupFailure>, bool)>,
    failure_recorded: bool,
    retry: Instant,
}
// Returning true forgets only a confirmed physical retirement. In particular,
// StaleTurn from SetupFailed can mean Stop fenced ordinary commands while the
// exact assignment still owes Retired.
fn retire(
    entry: &mut Entry,
    mut call: impl FnMut(Command) -> Result<ControlReply, Error>,
) -> Result<bool, Error> {
    let (code, confirmed) = entry.finished.ok_or(Error::InvalidRequest)?;
    if let Some(code) = code
        && !entry.failure_recorded
    {
        tracing::warn!(
            target: "koru::bots",
            event = "turn.setup_failed",
            thread = %entry.reservation.key.thread,
            code = ?code,
            retired = confirmed,
        );
        match call(Command::SetupFailed {
            reservation: entry.reservation,
            code,
            provenance: entry.provenance.clone(),
        })? {
            ControlReply::Done => entry.failure_recorded = true,
            ControlReply::Refused(Error::StaleTurn) if confirmed => entry.failure_recorded = true,
            _ if confirmed => return Ok(false),
            _ => return Err(Error::EngineUnavailable),
        }
    }
    if !confirmed {
        // The worker exits so its death releases the slot (BOTS-ENGINE.md).
        tracing::error!(
            target: "koru::bots",
            event = "worker.exiting_unretired",
            thread = %entry.reservation.key.thread,
        );
        return Err(Error::EngineUnavailable);
    }
    Ok(matches!(
        call(Command::Retired {
            reservation: entry.reservation,
            turn: entry.port.as_ref().and_then(|port| port.turn()),
            stats: entry.port.as_ref().and_then(|port| port.final_stats()),
        })?,
        ControlReply::Done | ControlReply::Refused(Error::StaleTurn)
    ))
}
/// The first Poll can arrive after a reservation has already been stopped.
/// Only the absence of any local provider on the thread proves it never ran.
fn stop_reservation(
    stop: Reservation,
    entry: Option<&Entry>,
    mut cancel: impl FnMut(Uuid),
    mut call: impl FnMut(Command) -> Result<ControlReply, Error>,
) -> Result<(), Error> {
    match entry {
        Some(entry) if entry.reservation == stop => cancel(stop.key.thread),
        Some(_) => {}
        None => {
            // A failed commit leaves the exact reservation in the next Poll.
            call(Command::Retired {
                reservation: stop,
                turn: None,
                stats: None,
            })?;
        }
    }
    Ok(())
}

fn exchange(stream: &mut koru_ipc::Stream, command: &Command) -> Result<ControlReply, Error> {
    koru_ipc::frame::write_frame(stream, VERSION, command).map_err(|_| Error::EngineUnavailable)?;
    let (version, reply) = koru_ipc::frame::read_frame::<_, super::Reply>(stream)
        .map_err(|_| Error::EngineUnavailable)?;
    if version != VERSION {
        return Err(Error::InvalidRequest);
    }
    match reply {
        super::Reply::Control(reply) => Ok(reply),
        super::Reply::Stop => Err(Error::WorkerReplaced),
        _ => Err(Error::Unauthenticated),
    }
}
fn failure(failure: &sessions::Failure) -> SetupFailure {
    match failure {
        sessions::Failure::Provider(failure)
            if failure.code == koru_session_protocol::ErrorCode::CapabilityNotNegotiated =>
        {
            SetupFailure::Unsupported
        }
        sessions::Failure::Provider(failure)
            if failure.diagnostic == ProviderDiagnostic::AuthenticationRequired =>
        {
            SetupFailure::AuthenticationRequired
        }
        sessions::Failure::Provider(failure) => match failure.diagnostic {
            ProviderDiagnostic::ReasoningRejected => SetupFailure::ReasoningRejected,
            ProviderDiagnostic::ModelUnavailable => SetupFailure::ModelUnavailable,
            _ if failure.code == koru_session_protocol::ErrorCode::ProviderModelUnavailable => {
                SetupFailure::ModelUnavailable
            }
            ProviderDiagnostic::RateLimited => SetupFailure::RateLimited,
            ProviderDiagnostic::QuotaExceeded => SetupFailure::QuotaExceeded,
            ProviderDiagnostic::ProviderOverloaded => SetupFailure::ProviderOverloaded,
            ProviderDiagnostic::MissingExecutable => SetupFailure::MissingExecutable,
            ProviderDiagnostic::VersionRejected | ProviderDiagnostic::InvalidVersion => {
                SetupFailure::ProviderVersion
            }
            ProviderDiagnostic::Timeout => SetupFailure::ProviderTimeout,
            ProviderDiagnostic::HandshakeRejected => SetupFailure::ProviderHandshake,
            ProviderDiagnostic::UnexpectedExit => SetupFailure::ProviderExited,
            _ => SetupFailure::Provider,
        },
        sessions::Failure::ProviderEnded => SetupFailure::RunEnded,
        sessions::Failure::RetirementUnconfirmed => SetupFailure::Retirement,
        sessions::Failure::Engine(Error::InputTooSmall) => SetupFailure::Input,
        sessions::Failure::Engine(Error::MemoryInTrash) => SetupFailure::MemoryInTrash,
        sessions::Failure::Engine(_) => SetupFailure::Context,
    }
}

pub(super) fn run(
    mut stream: koru_ipc::Stream,
    bootstrap: Bootstrap,
    database: BotDatabase,
    alive: Arc<AtomicBool>,
) -> Result<(), Error> {
    let registry = Arc::new(door::http::Registry::default());
    let server = door::http::Server::start(Arc::clone(&registry))?;
    let workspace = crate::workspace::endpoint(&bootstrap.root, &bootstrap.segment)?;
    let paths = Arc::new(paths::Paths::default());
    // Only paths are resolved here; actual bounded reads belong to sessions.
    let instructions = std::env::current_exe()
        .ok()
        .and_then(|exe| {
            let directory = exe.parent()?;
            let installation = if cfg!(target_os = "macos")
                && directory.file_name().is_some_and(|name| name == "MacOS")
            {
                directory.parent()?.join("Resources")
            } else {
                directory.to_path_buf()
            };
            let settings = koru_settings::SettingsPaths::for_channel_root(
                &bootstrap.root,
                koru_channel::channel_root().as_deref(),
                &bootstrap.segment,
            );
            Some(koru_delegate_preamble::session::Configuration::files(
                installation,
                settings.map(|paths| paths.session_instructions_file()),
            ))
        })
        .unwrap_or_default();
    let providers = Arc::new(builtin_providers_with_accounts(
        paths.clone(),
        koru_agent_accounts::Accounts::in_root(&bootstrap.root),
    ));
    let mut pool = sessions::Pool::new(bootstrap.incarnation, database)?;
    let (sender, receiver) = mpsc::sync_channel::<client::Request>(64);
    let client = client::Client(sender);
    let mut entries: BTreeMap<Uuid, Entry> = BTreeMap::new();
    let mut poll = Instant::now();
    let result = (|| {
        while alive.load(Ordering::Acquire) {
            // Every command also refreshes the registered connection's heartbeat.
            // Session/HTTP callers never own or lock the stream themselves.
            for request in receiver.try_iter().take(16) {
                let result = exchange(&mut stream, &request.command);
                let failed = result.as_ref().err().copied();
                let _ = request.reply.try_send(result);
                if let Some(error) = failed {
                    return Err(error);
                }
            }
            for finished in pool.finished() {
                if let Some(entry) = entries.get_mut(&finished.thread) {
                    let mapped = finished.result.as_ref().err().map(failure);
                    if matches!(mapped, Some(SetupFailure::AuthenticationRequired))
                        && let Some(LaunchAccount::Managed { id }) =
                            entry.provenance.as_ref().map(|p| &p.account)
                    {
                        let _ = koru_agent_accounts::Accounts::in_root(&bootstrap.root)
                            .mark_needs_sign_in(id);
                    }
                    entry.finished = Some((mapped, finished.retired));
                }
            }
            let now = Instant::now();
            let finishing: Vec<Uuid> = entries
                .iter()
                .filter(|(_, e)| e.finished.is_some() && now >= e.retry)
                .map(|(thread, _)| *thread)
                .collect();
            for thread in finishing {
                let entry = entries.get_mut(&thread).unwrap();
                entry.retry = now + Duration::from_secs(1);
                if retire(entry, |command| exchange(&mut stream, &command))? {
                    entries.remove(&thread);
                }
            }
            if now >= poll {
                poll = now + Duration::from_millis(200);
                let ControlReply::Work { starts, stops } = exchange(&mut stream, &Command::Poll)?
                else {
                    return Err(Error::InvalidRequest);
                };
                for stop in stops {
                    stop_reservation(
                        stop,
                        entries.get(&stop.key.thread),
                        |thread| {
                            pool.stop(thread);
                        },
                        |command| exchange(&mut stream, &command),
                    )?;
                }
                for reservation in starts {
                    if entries.contains_key(&reservation.key.thread) {
                        continue;
                    }
                    #[cfg(all(windows, feature = "cloud-bot-preview"))]
                    let mut conversation = None;
                    let (configuration, assigned) = match exchange(
                        &mut stream,
                        &Command::Configuration { reservation },
                    )? {
                        ControlReply::Configuration(configuration) => (configuration, false),
                        #[cfg(all(windows, feature = "cloud-bot-preview"))]
                        ControlReply::CloudConversation {
                            configuration,
                            owner,
                            main,
                            thread,
                            room,
                        } if thread == reservation.key.thread => {
                            conversation = Some(if room {
                                preview::Conversation::Room(owner, main)
                            } else {
                                preview::Conversation::Private(owner, main)
                            });
                            (configuration, false)
                        }
                        ControlReply::AssignedConfiguration(configuration) => (configuration, true),
                        ControlReply::Refused(Error::InvalidRequest) => {
                            tracing::warn!(target: "koru::bots", event = "turn.configuration_refused", thread = %reservation.key.thread);
                            entries.insert(
                                reservation.key.thread,
                                Entry {
                                    reservation,
                                    port: None,
                                    provenance: None,
                                    finished: Some((Some(SetupFailure::Configuration), true)),
                                    failure_recorded: false,
                                    retry: now,
                                },
                            );
                            continue;
                        }
                        ControlReply::Refused(_) => continue,
                        _ => return Err(Error::InvalidRequest),
                    };
                    // **The Bot's own account** (agent-accounts): held on
                    // the agent's default at its first run, so a default
                    // changed later does not move it; the person switches it
                    // in the Bot's own model popover (2026-11-30). Read for
                    // every turn, so a switch reaches the Bot at its next
                    // run. An account that cannot run stops the turn; it
                    // never falls back to another login (D12).
                    let provider = configuration.provider.as_str();
                    #[cfg(all(windows, feature = "cloud-bot-preview"))]
                    let guard = preview::placement(&bootstrap.root, bootstrap.bot);
                    #[cfg(all(windows, feature = "cloud-bot-preview"))]
                    let remote = !matches!(&guard, Ok(p) if p.ticket.is_none());
                    #[cfg(not(all(windows, feature = "cloud-bot-preview")))]
                    let remote = false;
                    let account = if remote {
                        None
                    } else {
                        let accounts = koru_agent_accounts::Accounts::in_root(&bootstrap.root);
                        let bot = bootstrap.bot.hyphenated().to_string();
                        let holder = koru_agent_accounts::Holder::Bot(&bot);
                        let held = accounts.hold(provider, holder).unwrap_or_else(|error| {
                            tracing::warn!(target: "koru::bots", event = "turn.account_unrecorded", %error);
                            None
                        });
                        match accounts.launch_env_for(provider, Some(holder)) {
                            Ok(account) => account,
                            Err(refusal) => {
                                tracing::warn!(target: "koru::bots", event = "turn.account_refused", thread = %reservation.key.thread, %refusal);
                                let code = match refusal {
                                    koru_agent_accounts::LaunchRefusal::NeedsSignIn => {
                                        SetupFailure::AuthenticationRequired
                                    }
                                    koru_agent_accounts::LaunchRefusal::Unavailable => {
                                        SetupFailure::Provider
                                    }
                                };
                                entries.insert(
                                    reservation.key.thread,
                                    Entry {
                                        reservation,
                                        port: None,
                                        provenance: Some(LaunchProvenance {
                                            provider: provider.to_owned(),
                                            account: held.map_or(LaunchAccount::Unknown, |id| {
                                                LaunchAccount::Managed { id }
                                            }),
                                        }),
                                        finished: Some((Some(code), true)),
                                        failure_recorded: false,
                                        retry: now,
                                    },
                                );
                                continue;
                            }
                        }
                    };
                    if !matches!(
                        exchange(&mut stream, &Command::Started { reservation })?,
                        ControlReply::Done
                    ) {
                        continue;
                    }
                    let provenance = LaunchProvenance {
                        provider: provider.to_owned(),
                        account: if remote {
                            LaunchAccount::Unknown
                        } else {
                            account
                                .as_ref()
                                .map_or(LaunchAccount::SystemDefault, |env| {
                                    LaunchAccount::Managed {
                                        id: env.account.clone(),
                                    }
                                })
                        },
                    };
                    let port = Arc::new(
                        ports::Port::new(
                            client.clone(),
                            reservation,
                            workspace.clone(),
                            server.endpoint(),
                            Arc::clone(&registry),
                            pool.journal_database(),
                            paths.clone(),
                        )
                        .with_root(bootstrap.root.clone())
                        .with_instructions(instructions.clone(), assigned)
                        .with_provenance(provenance.clone()),
                    );
                    let request = ManagedProviderRequest {
                        provider: configuration.provider,
                        executable: Default::default(),
                        working_directory: configuration
                            .working_folder
                            .map(std::path::PathBuf::from)
                            .unwrap_or_else(|| {
                                crate::folders::managed_path(&bootstrap.root, bootstrap.bot)
                            }),
                        delegation: None,
                        selection: Some(configuration.selection),
                        mcp_servers: vec![],
                        questions: true,
                        account,
                    };
                    let fresh = configuration.fresh_session;
                    // Neither a session from the old folder nor one from
                    // before the conversation changed agent.
                    let fresh_before_ms = configuration
                        .folder_since_ms
                        .max(configuration.switched_at_ms);
                    tracing::info!(
                        target: "koru::bots",
                        event = "turn.admitted",
                        thread = %reservation.key.thread,
                        provider = %request.provider.as_str(),
                        fresh,
                    );
                    let session_factory: Arc<dyn ManagedProviderFactory> = Arc::new(Factory {
                        registry: providers.clone(),
                        root: bootstrap.root.clone(),
                        bot: bootstrap.bot,
                        port: port.clone(),
                    });
                    #[cfg(all(windows, feature = "cloud-bot-preview"))]
                    let session_factory = {
                        let port = port.clone();
                        preview::wrap(
                            session_factory,
                            Some(bootstrap.root.clone()),
                            bootstrap.bot,
                            reservation.key.thread,
                            guard,
                            conversation,
                            Some(Arc::new(move |raw| port.peer_call(raw))),
                        )
                    };
                    let started = pool.admit(sessions::Start {
                        thread: reservation.key.thread,
                        worker: bootstrap.incarnation,
                        fresh,
                        fresh_before_ms,
                        request,
                        factory: session_factory,
                        port: port.clone(),
                    });
                    if let Err(error) = &started {
                        tracing::warn!(target: "koru::bots", event = "turn.admission_failed", thread = %reservation.key.thread, %error);
                    }
                    entries.insert(
                        reservation.key.thread,
                        Entry {
                            reservation,
                            port: Some(port),
                            provenance: Some(provenance),
                            finished: started.err().map(|_| (Some(SetupFailure::Provider), true)),
                            failure_recorded: false,
                            retry: now,
                        },
                    );
                }
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        Ok(())
    })();
    match &result {
        Ok(()) => tracing::info!(target: "koru::bots", event = "worker.stopping"),
        Err(error) => tracing::warn!(target: "koru::bots", event = "worker.stopping", %error),
    }
    // Close provider admission first. Let session threads confirm shutdown,
    // answering their queued carrier calls with failure once the pipe ended.
    for thread in entries.keys() {
        pool.stop(*thread);
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    while pool.occupied() > 0 && Instant::now() < deadline {
        for request in receiver.try_iter() {
            let _ = request.reply.try_send(Err(Error::EngineUnavailable));
        }
        pool.finished();
        std::thread::sleep(Duration::from_millis(10));
    }
    // Dropping signals HTTP shutdown without making an unconfirmed process
    // retirement wait on a remote tool call. Process containment is the final
    // fence; only the supervisor's death report releases engine capacity.
    drop(server);
    match result {
        Err(Error::WorkerReplaced) => Ok(()),
        result => result,
    }
}

#[cfg(test)]
mod tests;
