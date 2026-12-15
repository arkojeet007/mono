// SPDX-License-Identifier: MPL-2.0

use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
    mpsc,
};

use super::*;
use crate::Database;
mod context;
mod guest;
mod metrics;
#[cfg(all(feature = "guest-qualification", target_os = "linux"))]
pub(crate) use metrics::GuestMetrics;
mod purge;
mod recovery;

enum ActorCommand {
    ClockChanged,
    Hello(mpsc::SyncSender<Reply>),
    Status(mpsc::SyncSender<Reply>),
    AssignmentStatus(mpsc::SyncSender<Reply>),
    Capacity(mpsc::SyncSender<Reply>),
    RefreshCapacity(mpsc::SyncSender<Reply>),
    Person(crate::person::Request, mpsc::SyncSender<Reply>),
    Purge(purge::Request),
    Attachment(crate::attachments::Request, mpsc::SyncSender<Reply>),
    Creation(crate::creation::Request, mpsc::SyncSender<Reply>),
    Operation(crate::operations::control::Command, mpsc::SyncSender<Reply>),
    SessionCatalog(crate::authority::Secret, mpsc::SyncSender<Reply>),
    ResolveInput(
        crate::authority::Secret,
        crate::messages::Turn,
        Uuid,
        mpsc::SyncSender<Reply>,
    ),
    ResolveCall(
        crate::authority::Secret,
        Uuid,
        crate::authority::Descriptor,
        mpsc::SyncSender<Reply>,
    ),
    ResolveBotMemory(
        crate::authority::Secret,
        Uuid,
        crate::authority::Descriptor,
        mpsc::SyncSender<Reply>,
    ),
    WakeBot(uuid::Uuid, mpsc::SyncSender<Reply>),
    StopBot(uuid::Uuid, mpsc::SyncSender<Reply>),
    Stop,
}

pub(super) fn serve(
    bootstrap: Bootstrap,
    input: std::io::Stdin,
    policy: crate::launcher::Policy,
    host: crate::launcher::Host,
) -> Result<(), Error> {
    // Each early step says why it failed. A customer's engine ended within
    // two milliseconds of starting, six times, and the log held only
    // `engine_unavailable`, which every one of these steps answers with.
    let listener = koru_ipc::Listener::bind(endpoint(&bootstrap.root, &bootstrap.segment)?)
        .map_err(|error| {
            tracing::warn!(target: "koru::bots", event = "engine.start_failed", step = "bind", ?error);
            Error::EngineUnavailable
        })?;
    crate::claim_root(&bootstrap.root).inspect_err(|error| {
        tracing::warn!(target: "koru::bots", event = "engine.start_failed", step = "claim_root", %error);
    })?;
    let mut database = Database::open(&bootstrap.root).inspect_err(|error| {
        tracing::warn!(target: "koru::bots", event = "engine.start_failed", step = "database", %error);
    })?;
    let guest = host
        .connected()
        .map(|bot| guest::Binding::attach(&database, bot))
        .transpose()?;
    database.recover_interrupted_turns()?;
    database.connection.execute("DELETE FROM workers", [])?;
    let (worker_requests, worker_commands) = mpsc::sync_channel::<crate::carrier::Request>(64);
    let launcher = crate::launcher::Launcher::start_on(
        bootstrap.root.clone(),
        bootstrap.segment.clone(),
        policy,
        worker_requests,
        host,
    )?;
    let (sender, receiver) = mpsc::sync_channel(64);
    let launch_id = bootstrap.launch_id;
    let metrics_root = bootstrap.root.clone();
    let mut contexts = context::Jobs::new(
        crate::workspace::endpoint(&bootstrap.root, &bootstrap.segment)?,
        crate::authority::Secret::parse(bootstrap.authority.clone())?,
    );
    let mut recovery = recovery::Jobs::new(
        crate::workspace::endpoint(&bootstrap.root, &bootstrap.segment)?,
        crate::authority::Secret::parse(bootstrap.authority.clone())?,
    );
    let parent = sender.clone();
    koru_agent_worker::ParentPipe::new(input)
        .watch("koru-bots parent", move || {
            let _ = parent.send(ActorCommand::Stop);
        })
        .map_err(|_| Error::EngineUnavailable)?;
    let active = Arc::new(AtomicUsize::new(0));
    std::thread::Builder::new()
        .name("koru-bots accept".into())
        .spawn(move || {
            while let Ok(stream) = listener.accept() {
                if !koru_ipc::same_user(&stream) {
                    continue;
                }
                if active.fetch_add(1, Ordering::AcqRel) >= 16 {
                    active.fetch_sub(1, Ordering::AcqRel);
                    continue;
                }
                let permit = Permit(Arc::clone(&active));
                let sender = sender.clone();
                let identity = bootstrap.clone();
                let _ = std::thread::Builder::new()
                    .name("koru-bots connection".into())
                    .spawn(move || {
                        let _permit = permit;
                        handle(stream, &identity, sender, host);
                    });
            }
        })
        .map_err(|_| Error::EngineUnavailable)?;
    let mut pending = std::collections::VecDeque::new();
    let mut observations = crate::observations::LiveEvents::default();
    let mut metrics = metrics::Reader::start(&metrics_root, observations.boot())?;
    let mut answers = crate::questions::Transient::default();
    let mut admission = if host.local() {
        crate::capacity::Admission::new(launcher.capacity())
    } else {
        crate::capacity::Admission::for_guest(launcher.capacity())
    };
    let mut dispatch = true;
    let mut retry_dispatch = None;
    let mut pending_purges = purge::Pending::default();
    let mut routine_clock = crate::routines::clock::Clock::new();
    loop {
        // The offline guest has no entitlement, gateway or workspace grant.
        // Hold the scheduler from the very first scan, including on restart.
        if host.local() {
            match routine_clock.poll(&mut database, now_ms(), std::time::Instant::now()) {
                Ok(changed) => dispatch |= changed,
                Err(_) => routine_clock.retry(std::time::Instant::now()),
            }
            dispatch |= recovery.poll(&mut database, std::time::Instant::now());
            contexts.poll(&admission);
        }
        pending.extend(launcher.events());
        while let Some(event) = pending.pop_front() {
            let current = match &event {
                crate::launcher::Event::Registered {
                    bot, incarnation, ..
                } => launcher.last_heard(*bot, *incarnation).is_some(),
                _ => true,
            };
            if !current {
                continue;
            }
            if current && record_worker_event(&mut database, &event).is_err() {
                // Do not discard a death report or take down unrelated workers.
                // Keep it pending; commands continue to receive stable errors
                // while storage is unavailable. Failed registration cannot mint
                // authority because its worker row does not exist.
                if let crate::launcher::Event::Registered { bot, .. } = &event {
                    let _ = launcher.stop(*bot);
                }
                pending.push_front(event);
                break;
            }
            match event {
                crate::launcher::Event::CapacityChanged => {}
                crate::launcher::Event::Allocated { bot, incarnation }
                | crate::launcher::Event::Registered {
                    bot, incarnation, ..
                } => {
                    admission.bind_worker(bot, incarnation);
                    launcher.occupied(bot, incarnation, admission.occupied_by(bot, incarnation));
                }
                crate::launcher::Event::Ended { incarnation, .. } => {
                    admission.worker_ended(incarnation);
                    answers.prune(&database);
                }
            }
            dispatch = true;
            routine_clock.changed();
        }
        for request in worker_commands.try_iter().take(16) {
            let who = request.worker;
            if let Some(binding) = &guest
                && let Err(reason) = binding
                    .worker(
                        &database,
                        &admission,
                        who,
                        launcher.registered_incarnation(who.bot),
                    )
                    .and_then(|()| {
                        guest::admit_command(&request.command, &admission, who, || {
                            host.require_live()
                        })
                    })
            {
                let _ = request
                    .reply
                    .try_send(crate::carrier::Reply::Refused(reason));
                continue;
            }
            let context_assignment = match &request.command {
                crate::carrier::Command::Context { reservation } => Some(*reservation),
                _ => None,
            };
            let changes = matches!(&request.command,
                crate::carrier::Command::OwnTool { tool, .. }
                    if matches!(tool.as_str(), "message_bot" | "handoff_in_room" | "suggest_participant" | "create_routine" | "edit_routine" | "run_routine" | "delete_routine" | "set_routine_attention" | "show_card" | "clear_routine_reviews"))
                || !matches!(
                    request.command,
                    crate::carrier::Command::Poll
                        | crate::carrier::Command::Context { .. }
                        | crate::carrier::Command::Configuration { .. }
                        | crate::carrier::Command::Head { .. }
                        | crate::carrier::Command::Catalog { .. }
                        | crate::carrier::Command::Bind { .. }
                        | crate::carrier::Command::OwnTool { .. }
                        | crate::carrier::Command::Event { .. }
                        | crate::carrier::Command::OfferSteer { .. }
                        | crate::carrier::Command::Answers { .. }
                );
            dispatch |= changes;
            if changes {
                routine_clock.changed();
            }
            let response = crate::carrier::handle(
                &mut database,
                &mut admission,
                &mut answers,
                who,
                request.command,
                now_ms(),
            );
            let response = match response {
                crate::carrier::Reply::Observed(event) => observations
                    .push(event)
                    .map(|()| crate::carrier::Reply::Done)
                    .unwrap_or_else(crate::carrier::Reply::Refused),
                crate::carrier::Reply::LoadContext(sources) if host.connected().is_some() => {
                    // This guest has no Store, context gateway or workspace grants.
                    if sources.role.is_none()
                        && sources.memory.is_none()
                        && sources.knowledge.is_empty()
                    {
                        crate::carrier::Reply::Context(crate::workspace::Context {
                            role: None,
                            memory: None,
                            knowledge: vec![],
                        })
                    } else {
                        crate::carrier::Reply::Refused(Error::NotAllowed)
                    }
                }
                crate::carrier::Reply::LoadContext(sources) => contexts.request(
                    who,
                    context_assignment.expect("only Context prepares sources"),
                    sources,
                ),
                response => response,
            };
            launcher.occupied(
                who.bot,
                who.incarnation,
                admission.occupied_by(who.bot, who.incarnation),
            );
            let _ = request.reply.try_send(response);
        }
        // The registration stream stays open until Retired commits its last
        // report or Ended confirms that the worker died independently.
        if pending_purges.poll(
            &mut database,
            &admission,
            |bot| launcher.stop(bot),
            std::time::Instant::now,
        ) {
            answers.prune(&database);
            dispatch = true;
            routine_clock.changed();
            recovery.changed();
        }
        dispatch |= retry_dispatch.is_some_and(|deadline| std::time::Instant::now() >= deadline);
        if dispatch && (host.local() || host.connected().is_some()) {
            // A committed Stop remains discoverable even if the first read
            // after its commit fails. Never free a physical slot here.
            admission.set_capacity(launcher.capacity());
            retry_dispatch = match admission.refresh_stops(&database).and_then(|()| {
                host.require_live()?;
                dispatch_work(
                    &database,
                    &mut admission,
                    &launcher,
                    guest.as_ref(),
                    now_ms(),
                )
            }) {
                Ok(()) => None,
                Err(_) => Some(std::time::Instant::now() + std::time::Duration::from_secs(1)),
            };
            dispatch = false;
        }
        metrics.poll(
            &database,
            (launcher.capacity(), admission.occupied() as u32),
        );
        let command = match receiver.recv_timeout(std::time::Duration::from_millis(25)) {
            Ok(command) => command,
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        };
        match command {
            ActorCommand::ClockChanged => routine_clock.wake(),
            ActorCommand::RefreshCapacity(reply) => launcher.refresh_capacity(reply),
            ActorCommand::Creation(request, reply) => {
                let result = crate::creation::handle(&mut database, request, now_ms());
                let _ = reply.try_send(result.map(Reply::Creation).unwrap_or_else(Reply::Refused));
            }
            ActorCommand::Purge(request) => pending_purges.push(request),
            ActorCommand::Person(request, reply) => {
                if let Some(binding) = &guest
                    && let Err(reason) = host
                        .require_live()
                        .and_then(|()| binding.person(&database, &request))
                {
                    let _ = reply.try_send(Reply::Refused(reason));
                    continue;
                }
                #[cfg(all(windows, feature = "cloud-bot-preview", not(test)))]
                let _guards = match crate::cloud_route::guard_changes(&database, &request) {
                    Ok(guards) => guards,
                    Err(reason) => {
                        let _ = reply.try_send(Reply::Refused(reason));
                        continue;
                    }
                };
                if matches!(&request.command,crate::person::Command::Read{query} if query.metrics_workspace().is_some())
                {
                    metrics.request(request, reply);
                    continue;
                }
                let changes = request.command.changes();
                let result = crate::person::handle(
                    &mut database,
                    &observations,
                    &mut answers,
                    request,
                    now_ms(),
                );
                answers.prune(&database);
                let _ = reply.try_send(result.map(Reply::Person).unwrap_or_else(Reply::Refused));
                if changes {
                    dispatch = true;
                    routine_clock.changed();
                    recovery.changed();
                    // Bounded maintenance on normal work, never timer writes.
                    let _ = database.prune_receipt_answers(now_ms());
                }
            }
            ActorCommand::Attachment(request, reply) => {
                let result = crate::attachments::handle(&mut database, request);
                let _ =
                    reply.try_send(result.map(Reply::Attachment).unwrap_or_else(Reply::Refused));
            }
            ActorCommand::Operation(command, reply) => {
                let result = crate::operations::control::handle(&mut database, command, now_ms());
                let _ = reply.try_send(Reply::Operation(result));
                dispatch = true;
                routine_clock.changed();
                recovery.changed();
            }
            ActorCommand::SessionCatalog(secret, reply) => {
                let result = database
                    .boundary_catalog_grant(&secret)
                    .map(|grant| Reply::Catalog(CatalogGrant(grant)))
                    .unwrap_or_else(Reply::Refused);
                let _ = reply.try_send(result);
            }
            ActorCommand::ResolveInput(secret, turn, delivery, reply) => {
                let result = database
                    .resolve_input(&secret, turn, delivery)
                    .map(Reply::Input)
                    .unwrap_or_else(Reply::Refused);
                let _ = reply.try_send(result);
            }
            ActorCommand::ResolveCall(secret, binding, descriptor, reply) => {
                let result = database
                    .resolve_descriptor(&secret, binding, &descriptor)
                    .map(Reply::Resolved)
                    .unwrap_or_else(Reply::Refused);
                let _ = reply.try_send(result);
            }
            ActorCommand::ResolveBotMemory(secret, binding, descriptor, reply) => {
                let result = database
                    .resolve_descriptor(&secret, binding, &descriptor)
                    .and_then(|resolution| {
                        let raw_memory: Option<String> = database
                            .connection
                            .query_row(
                                "SELECT memory_page FROM bots WHERE id=?1 AND lifecycle='active'",
                                [resolution.bot.to_string()],
                                |row| row.get(0),
                            )
                            .map_err(|_| Error::NotAllowed)?;
                        let memory_page = raw_memory
                            .map(|id| Uuid::parse_str(&id).map_err(|_| Error::StorageUnavailable))
                            .transpose()?;
                        let seen_lists =
                            crate::seen::bot_lists(&database.connection, resolution.bot)?;
                        Ok(Reply::BotMemory {
                            resolution,
                            memory_page,
                            seen_lists,
                        })
                    })
                    .unwrap_or_else(Reply::Refused);
                let _ = reply.try_send(result);
            }
            ActorCommand::Hello(reply) => {
                let _ = reply.try_send(Reply::Hello { launch_id });
            }
            ActorCommand::Capacity(reply) => {
                let _ = reply.try_send(Reply::Capacity {
                    sessions: launcher.capacity(),
                });
            }
            ActorCommand::AssignmentStatus(reply) => {
                let _ = reply.try_send(Reply::AssignmentStatus {
                    engine_boot: observations.boot(),
                    assign_summary_rev: database.assign_summary_rev(),
                    metrics_rev: Some(metrics.rev),
                    metrics_live_rev: Some(metrics.live_rev),
                });
            }
            ActorCommand::Status(reply) => {
                if let Some(binding) = &guest
                    && let Err(reason) = binding.verify(&database)
                {
                    let _ = reply.try_send(Reply::Refused(reason));
                    continue;
                }
                let response = database
                    .status()
                    .map(|mut status| {
                        for worker in &mut status.workers {
                            if let (Ok(bot), Ok(incarnation)) = (
                                uuid::Uuid::parse_str(&worker.bot),
                                uuid::Uuid::parse_str(&worker.incarnation),
                            ) {
                                if let Some(at) = launcher.last_heard(bot, incarnation) {
                                    worker.last_heard_at_ms = at;
                                }
                            }
                        }
                        Reply::Status(status)
                    })
                    .unwrap_or_else(Reply::Refused);
                let _ = reply.try_send(response);
            }
            ActorCommand::WakeBot(bot, reply) => {
                let _ = reply.try_send(wake_bot(&database, bot, || {
                    if let Some(binding) = &guest {
                        host.require_live()?;
                        binding.verify_bot(&database, bot)?;
                    }
                    launcher.ensure(bot)
                }));
                dispatch = true;
            }
            ActorCommand::StopBot(bot, reply) => {
                let _ = reply.try_send(stop_bot(&mut database, launcher.incarnation(bot), || {
                    launcher.stop(bot)
                }));
            }
            ActorCommand::Stop => break,
        }
    }
    Ok(())
}

struct Permit(Arc<AtomicUsize>);
impl Drop for Permit {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

fn guest_command(bot: Uuid, command: &Command) -> bool {
    use crate::person::{Command as Person, Query};
    match command {
        Command::WakeBot { bot: target } | Command::StopBot { bot: target } => *target == bot,
        Command::Person(request)
            if request.owner == guest::OWNER && request.sender == guest::SENDER =>
        {
            match &request.command {
                Person::Send { envelope } => {
                    envelope.to == bot
                        && envelope.mentions.is_empty()
                        && envelope.attachments.is_empty()
                        && envelope.references.is_empty()
                        && envelope.in_reply_to.is_none()
                        && envelope.deadline_ms.is_none()
                        && envelope.reply_to == crate::messages::ReplyTo::Thread
                        && !envelope.body.trim().is_empty()
                        && envelope.body.len() <= 8192
                }
                Person::Read {
                    query: Query::History { .. },
                } => true,
                _ => false,
            }
        }
        _ => matches!(
            command,
            Command::Hello | Command::Capacity | Command::Status | Command::Stop
        ),
    }
}

fn handle(
    mut stream: koru_ipc::Stream,
    bootstrap: &Bootstrap,
    actor: mpsc::SyncSender<ActorCommand>,
    host: crate::launcher::Host,
) {
    koru_ipc::set_timeouts(&stream, Some(TIMEOUT));
    exchange(&mut stream, bootstrap, actor, host, std::time::Instant::now);
}

fn exchange(
    stream: &mut (impl std::io::Read + std::io::Write),
    bootstrap: &Bootstrap,
    actor: mpsc::SyncSender<ActorCommand>,
    host: crate::launcher::Host,
    now: impl Fn() -> std::time::Instant,
) {
    let Ok((version, request)) = koru_ipc::frame::read_frame::<_, Request>(stream) else {
        return;
    };
    if version != WIRE_VERSION {
        return;
    }
    let response = if !matches_authority(&request.authority, &bootstrap.authority) {
        Reply::Refused(Error::Unauthenticated)
    } else if host
        .connected()
        .is_some_and(|bot| !guest_command(bot, &request.command))
        || (!host.local()
            && host.connected().is_none()
            && !matches!(
                request.command,
                Command::Hello
                    | Command::Capacity
                    | Command::Status
                    | Command::Stop
                    | Command::WakeBot { .. }
                    | Command::StopBot { .. }
            ))
    {
        Reply::Refused(Error::InvalidRequest)
    } else {
        match request.command {
            Command::Creation(request) => {
                let (reply, answer) = mpsc::sync_channel(1);
                if actor
                    .try_send(ActorCommand::Creation(request, reply))
                    .is_err()
                {
                    Reply::Refused(Error::EngineUnavailable)
                } else {
                    answer
                        .recv_timeout(TIMEOUT)
                        .unwrap_or(Reply::Refused(Error::EngineUnavailable))
                }
            }
            Command::Person(request) if request.command.purge().is_some() => {
                purge::submit(request, &actor, now)
            }
            Command::Person(request) => {
                #[cfg(all(windows, feature = "cloud-bot-preview", not(test)))]
                if let Some(result) = crate::cloud_route::remote(&request) {
                    let reply = result.map(Reply::Person).unwrap_or_else(Reply::Refused);
                    let _ = koru_ipc::frame::write_frame(stream, WIRE_VERSION, &reply);
                    return;
                }
                let (reply, answer) = mpsc::sync_channel(1);
                if actor
                    .try_send(ActorCommand::Person(request, reply))
                    .is_err()
                {
                    Reply::Refused(Error::EngineUnavailable)
                } else {
                    answer
                        .recv_timeout(TIMEOUT)
                        .unwrap_or(Reply::Refused(Error::EngineUnavailable))
                }
            }
            Command::Attachment(request) => {
                let (reply, answer) = mpsc::sync_channel(1);
                if actor
                    .try_send(ActorCommand::Attachment(request, reply))
                    .is_err()
                {
                    Reply::Refused(Error::EngineUnavailable)
                } else {
                    answer
                        .recv_timeout(TIMEOUT)
                        .unwrap_or(Reply::Refused(Error::EngineUnavailable))
                }
            }
            Command::Operation(command) => {
                let (reply, answer) = mpsc::sync_channel(1);
                if actor
                    .try_send(ActorCommand::Operation(command, reply))
                    .is_err()
                {
                    Reply::Refused(Error::EngineUnavailable)
                } else {
                    answer
                        .recv_timeout(TIMEOUT)
                        .unwrap_or(Reply::Refused(Error::EngineUnavailable))
                }
            }
            Command::SessionCatalog { secret } => {
                let (reply, answer) = mpsc::sync_channel(1);
                if actor
                    .try_send(ActorCommand::SessionCatalog(secret, reply))
                    .is_err()
                {
                    Reply::Refused(Error::EngineUnavailable)
                } else {
                    answer
                        .recv_timeout(TIMEOUT)
                        .unwrap_or(Reply::Refused(Error::EngineUnavailable))
                }
            }
            Command::ResolveInput {
                secret,
                turn,
                delivery,
            } => {
                let (reply, answer) = mpsc::sync_channel(1);
                if actor
                    .try_send(ActorCommand::ResolveInput(secret, turn, delivery, reply))
                    .is_err()
                {
                    Reply::Refused(Error::EngineUnavailable)
                } else {
                    answer
                        .recv_timeout(TIMEOUT)
                        .unwrap_or(Reply::Refused(Error::EngineUnavailable))
                }
            }
            Command::ResolveCall {
                secret,
                binding,
                descriptor,
            } => {
                let (reply, answer) = mpsc::sync_channel(1);
                if actor
                    .try_send(ActorCommand::ResolveCall(
                        secret, binding, descriptor, reply,
                    ))
                    .is_err()
                {
                    Reply::Refused(Error::EngineUnavailable)
                } else {
                    answer
                        .recv_timeout(TIMEOUT)
                        .unwrap_or(Reply::Refused(Error::EngineUnavailable))
                }
            }
            Command::ResolveBotMemory {
                secret,
                binding,
                descriptor,
            } => {
                let (reply, answer) = mpsc::sync_channel(1);
                if actor
                    .try_send(ActorCommand::ResolveBotMemory(
                        secret, binding, descriptor, reply,
                    ))
                    .is_err()
                {
                    Reply::Refused(Error::EngineUnavailable)
                } else {
                    answer
                        .recv_timeout(TIMEOUT)
                        .unwrap_or(Reply::Refused(Error::EngineUnavailable))
                }
            }
            Command::ClockChanged => {
                if actor.try_send(ActorCommand::ClockChanged).is_ok() {
                    Reply::Queued
                } else {
                    Reply::Refused(Error::EngineUnavailable)
                }
            }
            Command::Hello
            | Command::Status
            | Command::AssignmentStatus
            | Command::Capacity
            | Command::RefreshCapacity => {
                let (reply, answer) = mpsc::sync_channel(1);
                let command = match request.command {
                    Command::Hello => ActorCommand::Hello(reply),
                    Command::Status => ActorCommand::Status(reply),
                    Command::AssignmentStatus => ActorCommand::AssignmentStatus(reply),
                    Command::RefreshCapacity => ActorCommand::RefreshCapacity(reply),
                    _ => ActorCommand::Capacity(reply),
                };
                if actor.try_send(command).is_err() {
                    Reply::Refused(Error::EngineUnavailable)
                } else {
                    answer
                        .recv_timeout(TIMEOUT)
                        .unwrap_or(Reply::Refused(Error::EngineUnavailable))
                }
            }
            Command::WakeBot { bot } | Command::StopBot { bot } => {
                let (reply, answer) = mpsc::sync_channel(1);
                let command = if matches!(request.command, Command::WakeBot { .. }) {
                    ActorCommand::WakeBot(bot, reply)
                } else {
                    ActorCommand::StopBot(bot, reply)
                };
                if actor.try_send(command).is_err() {
                    Reply::Refused(Error::EngineUnavailable)
                } else {
                    answer
                        .recv_timeout(TIMEOUT)
                        .unwrap_or(Reply::Refused(Error::EngineUnavailable))
                }
            }
            Command::Stop => {
                if actor.try_send(ActorCommand::Stop).is_ok() {
                    Reply::Stopping
                } else {
                    Reply::Refused(Error::EngineUnavailable)
                }
            }
        }
    };
    let _ = koru_ipc::frame::write_frame(stream, WIRE_VERSION, &response);
}

fn wake_bot(database: &Database, bot: Uuid, ensure: impl FnOnce() -> Result<(), Error>) -> Reply {
    let result = (|| {
        let enabled: bool = database.connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM bots b LEFT JOIN team t ON t.owner=b.owner WHERE b.id=?1 AND b.paused=0 AND b.lifecycle='active' AND COALESCE(t.paused,0)=0)",
            [bot.to_string()], |row| row.get(0),
        )?;
        if !enabled {
            return Err(Error::InvalidRequest);
        }
        ensure()
    })();
    result
        .map(|()| Reply::Queued)
        .unwrap_or_else(Reply::Refused)
}

fn stop_bot(
    database: &mut Database,
    incarnation: Option<Uuid>,
    stop: impl FnOnce() -> Result<(), Error>,
) -> Reply {
    // Commit revocation before asking the supervisor to end the process. A
    // slow shutdown must not leave the old provider able to start new effects.
    let result = (|| {
        if let Some(worker) = incarnation {
            database.interrupt_worker(worker)?;
        }
        stop()
    })();
    result
        .map(|()| Reply::Queued)
        .unwrap_or_else(Reply::Refused)
}

fn record_worker_event(
    database: &mut Database,
    event: &crate::launcher::Event,
) -> Result<(), Error> {
    match event {
        crate::launcher::Event::Allocated { .. } | crate::launcher::Event::CapacityChanged => {}
        crate::launcher::Event::Registered {
            bot,
            incarnation,
            at_ms,
        } => {
            database.connection.execute("INSERT INTO workers(bot,incarnation,started_at_ms,last_heard_at_ms) VALUES (?1,?2,?3,?3) ON CONFLICT(bot) DO UPDATE SET incarnation=excluded.incarnation,started_at_ms=excluded.started_at_ms,last_heard_at_ms=excluded.last_heard_at_ms",rusqlite::params![bot.to_string(),incarnation.to_string(),at_ms])?;
        }
        crate::launcher::Event::Ended { bot, incarnation } => {
            database.interrupt_worker(*incarnation)?;
            database.connection.execute(
                "DELETE FROM workers WHERE bot=?1 AND incarnation=?2",
                rusqlite::params![bot.to_string(), incarnation.to_string()],
            )?;
        }
    }
    Ok(())
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .min(i64::MAX as u128) as i64
}

fn dispatch_work(
    database: &Database,
    admission: &mut crate::capacity::Admission,
    launcher: &crate::launcher::Launcher,
    guest: Option<&guest::Binding>,
    now: i64,
) -> Result<(), Error> {
    while let Some(decision) = admission.next_checked(database, now.max(0) as u64, |key| {
        guest.map_or(Ok(()), |binding| binding.start(database, key))
    })? {
        match decision {
            crate::capacity::Decision::Start { reservation, .. } => {
                let bot = reservation.key.bot;
                if let Some(worker) = launcher.incarnation(bot) {
                    admission.bind_worker(bot, worker);
                    launcher.occupied(bot, worker, admission.occupied_by(bot, worker));
                } else if let Err(error) = launcher.ensure(bot) {
                    admission.withdraw(reservation)?;
                    return Err(error);
                }
            }
            // The next worker Poll observes the fenced stop assignment. The
            // slot remains occupied until its provider retirement is confirmed.
            crate::capacity::Decision::End(_) => {}
        }
    }
    Ok(())
}

fn matches_authority(supplied: &str, expected: &str) -> bool {
    supplied.len() == expected.len()
        && supplied
            .bytes()
            .zip(expected.bytes())
            .fold(0, |difference, (a, b)| difference | (a ^ b))
            == 0
}

#[cfg(test)]
mod tests;
