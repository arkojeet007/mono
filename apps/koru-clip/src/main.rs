// SPDX-License-Identifier: MPL-2.0

//! `koru-clip`: the helper a browser starts to save a page into Koru (web
//! clipper TECHNICAL §10).
//!
//! - **Starts** when the browser opens a port, and exits when it closes.
//! - **Standard output is the message stream.** Nothing else may print to
//!   it; logging goes to the root's log folder, as `koru-mcp`'s does.
//! - **An early failure is kept where somebody will look.** The browser
//!   throws away what a helper prints to standard error, so the log is
//!   opened first, and a failure before that goes to a one-line last-failure
//!   file beside it, which `koru-clip doctor` prints.

mod agent;
mod args;
mod doctor;
mod facts;
#[cfg(test)]
mod fake_koru;
mod root;
#[cfg(test)]
mod running_store;
mod serve;
#[cfg(test)]
mod served_store;
mod store;
mod watch;

use std::process::ExitCode;

use args::{Invocation, Platform};
use root::Root;

/// Failures only, unless `KORU_CLIP_DEBUG` asks for each stage. Ids, codes,
/// counts and times; never an address, a title or a page's text.
const LOG_FILTER: &str = "koru_clip=warn";
const DEBUG_FILTER: &str = "koru_clip=debug";

pub mod last_failure {
    //! The one-line file a failure goes to before the log is open.

    use std::path::PathBuf;

    use crate::root::Root;

    pub fn path(root: &Root) -> PathBuf {
        root.store()
            .join(koru_log::LOG_DIR)
            .join("koru-clip.last-failure")
    }

    /// Replace the file with one line: the time and a code. Best effort:
    /// a helper that cannot record its failure still must not print it.
    pub fn record(root: &Root, code: &str) {
        let path = path(root);
        if let Some(folder) = path.parent() {
            let _ = std::fs::create_dir_all(folder);
        }
        let at = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_secs());
        let _ = std::fs::write(path, format!("{at} {code}\n"));
    }
}

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let root = Root::resolve(std::env::var_os(koru_env::name::KORU_ROOT));
    let Some(invocation) = args::parse(&arguments, Platform::this()) else {
        // Not started by a browser this helper knows, nor `doctor`.
        if let Some(root) = &root {
            last_failure::record(root, "arguments");
        }
        return ExitCode::from(2);
    };
    let caller = match invocation {
        Invocation::Doctor => return ExitCode::from(doctor::run(root.as_ref()) as u8),
        Invocation::Browser(caller) => caller,
    };
    if !args::admitted(&caller, koru_browser_host::this_build_is_development()) {
        // Not Koru's extension: it is not spoken to at all.
        if let Some(root) = &root {
            last_failure::record(root, "origin");
        }
        return ExitCode::from(2);
    }
    let _logging = root.as_ref().map(|root| {
        let logs = root.store().join(koru_log::LOG_DIR);
        if let Err(error) = std::fs::create_dir_all(&logs) {
            last_failure::record(root, &format!("log:{:?}", error.kind()));
        }
        let filter = if koru_env::switch(koru_env::name::KORU_CLIP_DEBUG) {
            DEBUG_FILTER
        } else {
            LOG_FILTER
        };
        koru_log::init_file(&root.store(), "koru-clip.log", filter)
    });
    // Unlocked, because after `commit` it is read on a thread of its own
    // (`watch`); each read takes the lock for itself.
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout().lock();
    match serve::serve(root.as_ref(), stdin, &mut stdout) {
        serve::End::Done => ExitCode::SUCCESS,
        serve::End::Answered(code) => {
            tracing::warn!(
                code = ?code,
                root = %root.as_ref().map(|root| root.path.display().to_string()).unwrap_or_default(),
                "clip answered with an error"
            );
            ExitCode::SUCCESS
        }
    }
}
