// SPDX-License-Identifier: MPL-2.0

//! Fixed Linux guest launcher. Build separately with restricted-codex-helper.
//! The guest image installs this binary root:koru 0750 with only
//! cap_setuid,cap_setgid=ep. The trusted service runs as 10001:10001 (koru).
//! Provision 10002:10002 (koru-cli) with no other groups, a fresh private
//! tmpfs at /run/koru-cli, home and scratch there (0700), and an ephemeral
//! home/auth.json (0600). Use immutable root-owned /usr/libexec binaries.
//! The worker's child has joined the provider cgroup before exec. After
//! switching users no helper privilege or extra descriptor may reach Codex.

#[cfg(target_os = "linux")]
fn main() {
    if launch().is_err() {
        // Never echo the command, environment, credentials or provider errors.
        std::process::exit(126);
    }
}

#[cfg(not(target_os = "linux"))]
fn main() {
    std::process::exit(126);
}

#[cfg(target_os = "linux")]
use std::{ffi::OsString, process::Command};

#[cfg(target_os = "linux")]
const HOME: &str = "/run/koru-cli/home";
#[cfg(target_os = "linux")]
const SCRATCH: &str = "/run/koru-cli/scratch";

#[cfg(target_os = "linux")]
fn invocation(
    mut args: impl Iterator<Item = OsString>,
    bearer: Option<OsString>,
) -> Result<Command, ()> {
    let mut args = args.by_ref().peekable();
    let fixed = |program: &str| {
        let mut command = Command::new(program);
        command
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", HOME)
            .env("TMPDIR", SCRATCH)
            .current_dir(SCRATCH);
        command
    };
    if args.peek().is_some_and(|arg| arg == "--probe-acp") {
        args.next();
        if bearer.is_some() {
            return Err(());
        }
        let mut command;
        match args.next().as_deref().and_then(|a| a.to_str()) {
            Some("claude") => {
                command = fixed("/cli/node");
                command
                    .arg("/cli/node_modules/@agentclientprotocol/claude-agent-acp/dist/index.js")
                    .env("CLAUDE_CODE_EXECUTABLE", "/cli/claude");
            }
            Some("opencode") => {
                command = fixed("/cli/opencode");
                command.arg("acp").env("OPENCODE_DISABLE_AUTOUPDATE", "1");
            }
            Some("kimi") => {
                command = fixed("/cli/node");
                command.args([
                    "/cli/kimi/node_modules/@moonshot-ai/kimi-code/dist/main.mjs",
                    "acp",
                ]);
            }
            Some("devin") => {
                command = fixed("/cli/devin");
                command.arg("acp");
            }
            Some("antigravity") => {
                command = fixed("/cli/agy_acp_server.par");
                command.arg("--uid=");
            }
            Some("grok") => {
                command = fixed("/cli/grok");
                command
                    .args(["agent", "stdio"])
                    .env("GROK_SUBAGENTS", "0")
                    .env("GROK_DISABLE_AUTOUPDATER", "1");
            }
            _ => return Err(()),
        }
        if args.next().is_some() {
            return Err(());
        }
        return Ok(command);
    }
    let mut command = fixed("/usr/libexec/koru-codex");
    command.env("CODEX_HOME", HOME);
    match args.next().as_deref().and_then(|a| a.to_str()) {
        Some("--version") => {
            command.arg("--version");
        }
        Some(mode @ ("--app-server" | "--no-workspace-tools")) => {
            command.args(["app-server", "--stdio"]);
            if mode == "--no-workspace-tools" {
                if bearer.is_some() {
                    return Err(());
                }
                command.args(["-c", "mcp_servers={}"]);
            } else {
                let port = args
                    .next()
                    .and_then(|s| s.to_str()?.parse::<u16>().ok())
                    .filter(|p| *p != 0)
                    .ok_or(())?;
                let token = koru_env::name::KORU_RUN_MCP_TOKEN;
                let bearer = bearer.filter(|s| !s.is_empty()).ok_or(())?;
                command.env(token, bearer);
                for setting in [
                    format!("mcp_servers.koru_run.url='http://127.0.0.1:{port}/mcp'"),
                    "mcp_servers.koru_run.enabled_tools=['create_document','read_document']"
                        .to_owned(),
                    format!("mcp_servers.koru_run.bearer_token_env_var='{token}'"),
                ] {
                    command.arg("-c").arg(setting);
                }
            }
            for setting in [
                "features.multi_agent=false",
                "features.multi_agent_v2=false",
                "features.shell_tool=false",
                "web_search='live'",
            ] {
                command.arg("-c").arg(setting);
            }
        }
        _ => return Err(()),
    }
    if args.next().is_some() {
        return Err(());
    }
    Ok(command)
}

#[cfg(target_os = "linux")]
fn launch() -> Result<(), ()> {
    use std::{
        env, fs,
        mem::MaybeUninit,
        os::unix::{fs::MetadataExt, process::CommandExt},
    };
    const TRUSTED: u32 = 10001;
    const PROVIDER: u32 = 10002;
    if env::args_os().nth(1).is_some_and(|a| a == "--probe-acp")
        && !std::path::Path::new("/etc/koru-acp-probe").is_file()
    {
        return Err(());
    }

    let mut command = invocation(
        env::args_os().skip(1),
        env::var_os(koru_env::name::KORU_RUN_MCP_TOKEN),
    )?;
    let membership = fs::read_to_string("/proc/self/cgroup").map_err(|_| ())?;
    let worker = membership
        .trim_end()
        .strip_prefix("0::/")
        .and_then(|s| s.strip_suffix("/session"))
        .and_then(|s| s.rsplit_once("/providers-"))
        .map(|(_, id)| id)
        .ok_or(())?;
    if worker.len() != 32 || !worker.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(());
    }

    // SAFETY: this executable has one thread. All pointer arguments are
    // either unused for zero-sized arrays or point to writable local storage.
    // The inherited stdio pipes remain open across exec.
    unsafe {
        if libc::getuid() != TRUSTED
            || libc::geteuid() != TRUSTED
            || libc::getgid() != TRUSTED
            || libc::getegid() != TRUSTED
            || libc::syscall(libc::SYS_close_range, 3u32, u32::MAX, 0u32) != 0
            || libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0
            || libc::prctl(
                libc::PR_CAP_AMBIENT,
                libc::PR_CAP_AMBIENT_CLEAR_ALL,
                0,
                0,
                0,
            ) != 0
            || libc::setgroups(0, std::ptr::null()) != 0
            || libc::setresgid(PROVIDER, PROVIDER, PROVIDER) != 0
            || libc::setresuid(PROVIDER, PROVIDER, PROVIDER) != 0
            || libc::getuid() != PROVIDER
            || libc::geteuid() != PROVIDER
            || libc::getgid() != PROVIDER
            || libc::getegid() != PROVIDER
            || libc::getgroups(0, std::ptr::null_mut()) != 0
        {
            return Err(());
        }
        libc::umask(0o077);
        // A non-root UID switch can retain file capabilities until exec.
        // Drop even those before examining any provider-writable path.
        #[repr(C)]
        struct Header {
            version: u32,
            pid: i32,
        }
        let header = Header {
            version: 0x20080522,
            pid: 0,
        };
        let empty = [0u32; 6];
        if libc::syscall(libc::SYS_capset, &header, empty.as_ptr()) != 0 {
            return Err(());
        }
    }
    for (path, mode) in [
        (HOME, 0o700),
        (SCRATCH, 0o700),
        ("/run/koru-cli/home/auth.json", 0o600),
    ] {
        let attr = fs::symlink_metadata(path).map_err(|_| ())?;
        if attr.uid() != PROVIDER
            || attr.mode() & 0o7777 != mode
            || if mode == 0o700 {
                !attr.is_dir()
            } else {
                !attr.is_file()
            }
        {
            return Err(());
        }
        let path = std::ffi::CString::new(path).map_err(|_| ())?;
        let mut stat = MaybeUninit::<libc::statfs>::uninit();
        // SAFETY: statfs writes the complete structure on success only.
        if unsafe {
            libc::statfs(path.as_ptr(), stat.as_mut_ptr()) != 0
                || stat.assume_init().f_type != libc::TMPFS_MAGIC
        } {
            return Err(());
        }
    }
    let _ = command.exec();
    Err(())
}

#[cfg(all(test, target_os = "linux"))]
mod tests;
