// SPDX-License-Identifier: MPL-2.0

//! `koru-clip doctor`: what a person runs when saving does not work.
//!
//! It reads the registration and **dials the gateway itself**, so it reports
//! what a browser-started helper would meet, not what Koru believes. Counts
//! and codes only: no workspace's name is printed, since a doctor's output is
//! what gets pasted into an issue.

use std::time::Instant;

use crate::root::Root;
use crate::{agent, last_failure};

pub fn run(root: Option<&Root>) -> i32 {
    let Some(root) = root else {
        println!("root: missing or invalid (KORU_ROOT must be an absolute folder that exists)");
        return 1;
    };
    println!(
        "root: {} ({})",
        root.path.display(),
        if root.explicit {
            "KORU_ROOT"
        } else {
            "the channel's own"
        }
    );
    match koru_browser_host::Setup::from_environment(&root.path, root.explicit) {
        Ok(setup) => match koru_browser_host::state(&setup, &koru_browser_host::NativeWriter) {
            Ok(places) if places.is_empty() => println!("registered: nowhere"),
            Ok(places) => {
                for (target, registration) in places {
                    println!("registered for {}: {registration:?}", target.code());
                }
            }
            Err(skipped) => println!("registered: not by this build ({})", skipped.code()),
        },
        Err(error) => println!("registered: could not be read ({})", error.kind()),
    }
    let deadline = Instant::now() + crate::serve::REACH_KORU;
    match koru_api_client::Client::connect_by(
        koru_channel::segment(),
        root.explicit_path(),
        &[],
        deadline,
    ) {
        Ok(_) => println!("gateway: answers"),
        Err(error) => println!("gateway: does not answer ({})", error.code.as_str()),
    }
    match agent::clip_target(root, deadline) {
        Ok(answer) => match answer.target {
            Some(target) => println!(
                "a clip would go to: workspace {}, in front for {} ms",
                target.workspace, target.settled_for_ms
            ),
            None => println!("a clip would go to: nowhere yet (no window has said what it shows)"),
        },
        Err(agent::Unavailable(code)) => println!("agent: does not answer ({code})"),
    }
    match std::fs::read_to_string(last_failure::path(root)) {
        Ok(line) => println!("last failure: {}", line.trim_end()),
        Err(_) => println!("last failure: none recorded"),
    }
    0
}
