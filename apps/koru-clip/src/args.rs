// SPDX-License-Identifier: MPL-2.0

//! The browser's arguments (TECHNICAL §10, the table under *The helper*).
//!
//! **An argument that is not understood is not run.** The parser accepts
//! exactly the shapes each browser passes, and refuses anything else: an
//! extra argument, a reordered pair, a flag it does not know.

use std::path::PathBuf;

/// What started this process.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Invocation {
    /// `koru-clip doctor`, from a person in a terminal.
    Doctor,
    Browser(Caller),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Caller {
    /// Chrome or Edge: the calling extension's origin.
    Chromium { origin: String },
    /// Firefox: the host manifest's path, then the add-on's id.
    Firefox { manifest: PathBuf, addon: String },
}

/// Where the arguments came from: the browsers pass different ones.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Platform {
    /// macOS and Linux: Chrome and Edge pass the origin alone.
    Unix,
    /// Windows: Chrome and Edge pass the origin, then `--parent-window=`.
    Windows,
}

impl Platform {
    pub const fn this() -> Self {
        if cfg!(windows) {
            Self::Windows
        } else {
            Self::Unix
        }
    }
}

/// Parse the arguments after the program's name.
pub fn parse(args: &[String], platform: Platform) -> Option<Invocation> {
    match (args, platform) {
        ([doctor], _) if doctor == "doctor" => Some(Invocation::Doctor),
        ([origin], Platform::Unix) if is_chromium_origin(origin) => {
            Some(Invocation::Browser(Caller::Chromium {
                origin: origin.clone(),
            }))
        }
        // The number is a window handle: `0` when the caller is a background
        // worker, as this extension's is. Parsed as a number and not used.
        ([origin, parent], Platform::Windows)
            if is_chromium_origin(origin) && is_parent_window(parent) =>
        {
            Some(Invocation::Browser(Caller::Chromium {
                origin: origin.clone(),
            }))
        }
        ([manifest, addon], _) if is_manifest_path(manifest) && is_addon_id(addon) => {
            Some(Invocation::Browser(Caller::Firefox {
                manifest: PathBuf::from(manifest),
                addon: addon.clone(),
            }))
        }
        _ => None,
    }
}

/// `chrome-extension://<id>/`, the id being Chrome's 32 letters `a` to `p`.
fn is_chromium_origin(origin: &str) -> bool {
    origin
        .strip_prefix("chrome-extension://")
        .and_then(|rest| rest.strip_suffix('/'))
        .is_some_and(|id| id.len() == 32 && id.bytes().all(|byte| (b'a'..=b'p').contains(&byte)))
}

fn is_parent_window(argument: &str) -> bool {
    argument
        .strip_prefix("--parent-window=")
        .is_some_and(|number| {
            !number.is_empty()
                && number.bytes().all(|byte| byte.is_ascii_digit())
                && number.parse::<u64>().is_ok()
        })
}

fn is_manifest_path(argument: &str) -> bool {
    let path = std::path::Path::new(argument);
    path.is_absolute()
        && path
            .extension()
            .is_some_and(|extension| extension == "json")
}

/// A Firefox add-on id: an email-like name or a braced UUID. Never a flag.
fn is_addon_id(argument: &str) -> bool {
    !argument.is_empty()
        && !argument.starts_with('-')
        && !argument.starts_with("chrome-extension:")
        && (argument.contains('@') || (argument.starts_with('{') && argument.ends_with('}')))
}

/// Whether the caller is one this build accepts.
///
/// - **Chromium:** the origin must be one Koru registered. A development
///   build accepts only the development id; a shipped build, none until the
///   store's id arrives in slice 6 (D23). So nobody reaches an installed
///   Koru's helper by loading an unpacked copy of the extension.
/// - **Firefox:** no add-on id is accepted in slice 1, and the manifest path
///   would have to be the one Koru registered.
pub fn admitted(caller: &Caller, development: bool) -> bool {
    match caller {
        Caller::Chromium { origin } => koru_browser_host::accepted_chromium_origins(development)
            .iter()
            .any(|accepted| accepted == origin),
        Caller::Firefox { .. } => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DEV: &str = "chrome-extension://ifdpbejdcoifdndadgliliffincnnehc/";
    const OTHER: &str = "chrome-extension://aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/";

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|argument| (*argument).to_owned()).collect()
    }

    fn chromium(origin: &str) -> Option<Invocation> {
        Some(Invocation::Browser(Caller::Chromium {
            origin: origin.into(),
        }))
    }

    /// Every row of TECHNICAL §10's table.
    #[test]
    fn every_row_of_the_table_is_accepted() {
        assert_eq!(parse(&args(&[DEV]), Platform::Unix), chromium(DEV));
        assert_eq!(
            parse(&args(&[DEV, "--parent-window=0"]), Platform::Windows),
            chromium(DEV)
        );
        assert_eq!(
            parse(
                &args(&[DEV, "--parent-window=18446744073709551615"]),
                Platform::Windows
            ),
            chromium(DEV),
            "a large handle"
        );
        let firefox = if cfg!(windows) {
            r"C:\Koru\do.koru.clip.firefox.json"
        } else {
            "/opt/koru/do.koru.clip.firefox.json"
        };
        for platform in [Platform::Unix, Platform::Windows] {
            assert_eq!(
                parse(&args(&[firefox, "clip@example.org"]), platform),
                Some(Invocation::Browser(Caller::Firefox {
                    manifest: firefox.into(),
                    addon: "clip@example.org".into(),
                }))
            );
        }
        assert_eq!(
            parse(&args(&["doctor"]), Platform::Unix),
            Some(Invocation::Doctor)
        );
    }

    #[test]
    fn anything_else_is_refused() {
        for (list, platform) in [
            (vec![], Platform::Unix),
            // An extra argument.
            (vec![DEV, "extra"], Platform::Unix),
            (vec![DEV, "--parent-window=0", "extra"], Platform::Windows),
            // Windows' shape on a Mac, and the Mac's on Windows.
            (vec![DEV, "--parent-window=0"], Platform::Unix),
            (vec![DEV], Platform::Windows),
            // A reordered pair.
            (vec!["--parent-window=0", DEV], Platform::Windows),
            (vec!["clip@example.org", "/a/b.json"], Platform::Unix),
            // Not a number, a sign, empty, too large.
            (vec![DEV, "--parent-window=x"], Platform::Windows),
            (vec![DEV, "--parent-window=-1"], Platform::Windows),
            (vec![DEV, "--parent-window="], Platform::Windows),
            (
                vec![DEV, "--parent-window=18446744073709551616"],
                Platform::Windows,
            ),
            // Not an origin.
            (
                vec!["chrome-extension://ifdpbejdcoifdndadgliliffincnnehc"],
                Platform::Unix,
            ),
            (
                vec!["chrome-extension://IFDPBEJDCOIFDNDADGLILIFFINCNNEHC/"],
                Platform::Unix,
            ),
            (
                vec!["chrome-extension://zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz/"],
                Platform::Unix,
            ),
            (vec!["https://example.org/"], Platform::Unix),
            // A relative manifest path, a flag for an id.
            (vec!["koru.json", "clip@example.org"], Platform::Unix),
            (vec!["/a/b.json", "--id"], Platform::Unix),
            (vec!["doctor", "now"], Platform::Unix),
        ] {
            assert_eq!(parse(&args(&list), platform), None, "{list:?}");
        }
    }

    #[test]
    fn a_development_build_admits_only_the_development_id() {
        let dev = Caller::Chromium { origin: DEV.into() };
        let other = Caller::Chromium {
            origin: OTHER.into(),
        };
        assert!(admitted(&dev, true));
        assert!(!admitted(&other, true), "a wrong origin");
    }

    /// The origin check built as the shipped channel refuses the development
    /// id (PLAN Increment 1, step 6; D23).
    #[test]
    fn a_shipped_build_refuses_the_development_id() {
        let dev = Caller::Chromium { origin: DEV.into() };
        assert!(!admitted(&dev, false));
    }

    #[test]
    fn no_firefox_add_on_is_admitted_in_slice_1() {
        let firefox = Caller::Firefox {
            manifest: "/a/do.koru.clip.firefox.json".into(),
            addon: "clip@example.org".into(),
        };
        assert!(!admitted(&firefox, true), "a wrong id, or any id");
    }
}
