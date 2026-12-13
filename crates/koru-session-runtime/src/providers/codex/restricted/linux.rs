// SPDX-License-Identifier: MPL-2.0

use super::{BINARY, ProviderGroup, SCRATCH, check_request, group, refuse, tool_port};
use crate::providers::{
    AgentControl, DEFAULT_PROBE_TIMEOUT, ManagedProvider, ManagedProviderFactory,
    ManagedProviderRequest, ProviderFailure, ProviderStage, ProviderVersion,
    codex::{CodexConfig, CodexControl, launch, probe},
    process::{ProcessTree, StdioJsonRpc},
};
use std::{
    fs,
    io::{self, Read},
    os::{fd::AsRawFd, unix::fs::MetadataExt},
    path::PathBuf,
    process::{Command, Stdio},
    sync::Arc,
    time::{Duration, Instant},
};

const HELPER: &str = "/usr/libexec/koru-codex-launch";

/// Explicit Linux provider factory for a qualified, single-worker guest.
///
/// The trusted supervisor holds the exclusive guest lock. At startup it must
/// call [Self::reap_stale] before admitting work. In the worker, instantiate
/// once per incarnation with its UUID bytes and the image's exact version.
/// Pass the fixed executable and scratch path below in the managed request,
/// with a loopback grant for read_document and create_document, no desktop
/// account, no additional servers, and explicit auto-review on every turn.
/// After worker death the supervisor must confirm [Self::retire] before
/// returning capacity. Never fall back to the ordinary desktop factory.
///
/// The service cgroup must have bounded cpu, pids and memory delegated, with
/// trusted processes moved to its 'trusted' leaf. The guest image provisions
/// the immutable helper, executable and private tmpfs described by the
/// koru-codex-launch binary. This factory alone does not qualify that image.
#[derive(Clone)]
pub struct RestrictedCodex {
    omit_workspace_tools: bool,
    worker: PathBuf,
    pin: ProviderVersion,
    deadline: Option<Instant>,
}

fn startup(e: io::Error) -> ProviderFailure {
    ProviderFailure::io(ProviderStage::Spawn, &e)
}

impl RestrictedCodex {
    /// One fresh provider session per proof run. The budget includes the
    /// version probe, handshake and tool calls. A turn cannot reset it.
    pub const MAX_RUN: Duration = Duration::from_secs(120);
    pub const EXECUTABLE: &'static str = BINARY;
    pub const WORKING_DIRECTORY: &'static str = SCRATCH;

    pub fn new(incarnation: [u8; 16], pin: ProviderVersion) -> Result<Self, ProviderFailure> {
        if incarnation == [0; 16] {
            return Err(refuse());
        }
        let pin = probe::admit(pin)?;
        for file in [HELPER, BINARY] {
            let attr = fs::symlink_metadata(file).map_err(startup)?;
            if !attr.is_file()
                || attr.uid() != 0
                || attr.mode() & 0o6022 != 0
                || (file == HELPER && (attr.gid() != 10001 || attr.mode() & 0o777 != 0o750))
            {
                return Err(refuse());
            }
        }
        Ok(Self {
            omit_workspace_tools: false,
            worker: group::worker(incarnation).map_err(startup)?,
            pin,
            // One factory per run. Its clones and every prepare/retry share
            // this ceiling even if the caller supplies no earlier deadline.
            deadline: Some(Instant::now() + Self::MAX_RUN),
        })
    }

    /// Keep the engine's normal mint and claim lifecycle but install no
    /// workspace tool server or token in the isolated provider.
    pub fn without_workspace_tools(mut self) -> Self {
        self.omit_workspace_tools = true;
        self
    }

    /// Carry an earlier cutoff from admission through provider startup.
    /// Repeated calls may only shorten the remaining time.
    pub fn with_deadline(mut self, deadline: Instant) -> Self {
        self.deadline = Some(self.deadline.map_or(deadline, |prior| prior.min(deadline)));
        self
    }

    pub fn reap_stale() -> io::Result<()> {
        group::cleanup(None)
    }

    pub fn retire(incarnation: [u8; 16]) -> io::Result<()> {
        group::cleanup(Some(incarnation))
    }

    fn command(&self) -> Result<(Command, ProviderGroup), ProviderFailure> {
        let mut command = Command::new(HELPER);
        command.env_clear().current_dir("/").stderr(Stdio::null());
        let group = ProviderGroup::arm(
            &self.worker,
            &mut command,
            self.deadline.ok_or_else(refuse)?,
        )
        .map_err(startup)?;
        Ok((command, group))
    }

    fn verify_pin(&self) -> Result<(), ProviderFailure> {
        // An ordinary version probe inherits the desktop's UID and environment.
        // Use the same helper as the actual session, without a tool credential.
        let (mut command, group) = self.command()?;
        let mut child = command
            .arg("--version")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()
            .map_err(startup)?;
        let deadline = Instant::now() + DEFAULT_PROBE_TIMEOUT;
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break Ok(status),
                Ok(None) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(10))
                }
                _ => break Err(refuse()),
            }
        };
        // Kill descendants holding a pipe before reading. A probe flooding
        // stdout blocks against the kernel pipe and reaches the deadline.
        group.retire(&mut child)?;
        let status = status?;
        let mut bytes = Vec::new();
        let pipe = child.stdout.take().ok_or_else(refuse)?;
        // Never block on an unexpectedly retained write end after retirement.
        // SAFETY: the pipe owns its read fd for the entire fcntl call.
        if unsafe { libc::fcntl(pipe.as_raw_fd(), libc::F_SETFL, libc::O_NONBLOCK) } < 0 {
            return Err(startup(io::Error::last_os_error()));
        }
        pipe.take(4097).read_to_end(&mut bytes).map_err(startup)?;
        super::check_version(&self.pin, status.success(), &bytes)
    }

    pub(in crate::providers::codex) fn spawn(
        &self,
        config: &CodexConfig,
    ) -> Result<StdioJsonRpc, ProviderFailure> {
        let launch = config.delegation.as_ref().ok_or_else(refuse)?;
        let port = tool_port(launch, self.omit_workspace_tools)?;
        let (mut command, group) = self.command()?;
        if self.omit_workspace_tools {
            command.arg("--no-workspace-tools");
        } else {
            command
                .arg("--app-server")
                .arg(port.to_string())
                .envs(launch::child_env(Some(launch)));
        }
        StdioJsonRpc::spawn_prepared(
            command,
            ProcessTree {
                restricted: Some(group),
            },
            config.maximum_frame_bytes,
            config.maximum_frame_bytes,
            config.wake.clone(),
        )
    }
}

#[cfg(test)]
impl RestrictedCodex {
    pub(in crate::providers::codex) fn replay() -> Self {
        Self {
            omit_workspace_tools: false,
            worker: PathBuf::new(),
            pin: "0.166.0".parse().unwrap(),
            deadline: None,
        }
    }
}

impl RestrictedCodex {
    fn config(&self, request: ManagedProviderRequest) -> Result<CodexConfig, ProviderFailure> {
        check_request(&request, self.omit_workspace_tools)?;
        let session = self.clone();
        session.verify_pin()?;
        let mut config = CodexConfig::new(
            BINARY,
            SCRATCH,
            self.pin.clone(),
            Arc::new(crate::NoopAttachmentPathResolver),
        )?
        .with_delegation(request.delegation)
        .with_selection(request.selection);
        config.restricted = Some(session);
        Ok(config)
    }

    /// Check the pinned CLI and the app-server's Linux identity through the
    /// same restricted launcher. Never start a thread or submit a model turn.
    pub fn verify_startup(&self, request: ManagedProviderRequest) -> Result<(), ProviderFailure> {
        let mut control = CodexControl::new(self.config(request)?);
        control.initialize()?;
        control.shutdown()
    }
}

impl ManagedProviderFactory for RestrictedCodex {
    fn supports_model_selection(&self) -> bool {
        true
    }

    fn create(&self, request: ManagedProviderRequest) -> Result<ManagedProvider, ProviderFailure> {
        let config = self.config(request)?;
        Ok(ManagedProvider {
            wake: config.wake.clone(),
            control: Box::new(CodexControl::new(config)),
        })
    }
}
