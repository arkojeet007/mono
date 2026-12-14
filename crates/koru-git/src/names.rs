// SPDX-License-Identifier: MPL-2.0

//! Worktree name derivation, local branch validation and path comparison.

/// Maximum number of words taken from a task when deriving a worktree name (C6).
pub const MAX_SLUG_WORDS: usize = 5;

/// Maximum character length of a derived worktree name (C6).
pub const MAX_SLUG_CHARS: usize = 40;

/// Derive a worktree/branch slug from a task description (C6):
/// lowercase ASCII words joined by `-`, at most 5 words and 40 characters.
/// Returns `"worktree"` if the task contains no ASCII alphanumeric characters.
pub fn slugify_task(task: &str) -> String {
    let mut words: Vec<String> = Vec::new();
    let mut current = String::new();

    for ch in task.chars() {
        if ch.is_ascii_alphanumeric() {
            current.push(ch.to_ascii_lowercase());
        } else if !current.is_empty() {
            words.push(std::mem::take(&mut current));
            if words.len() >= MAX_SLUG_WORDS {
                break;
            }
        }
    }
    if !current.is_empty() && words.len() < MAX_SLUG_WORDS {
        words.push(current);
    }

    if words.is_empty() {
        return "worktree".to_owned();
    }

    let mut out = String::new();
    for word in words {
        if out.is_empty() {
            if word.len() <= MAX_SLUG_CHARS {
                out.push_str(&word);
            } else {
                out.push_str(&word[..MAX_SLUG_CHARS]);
                break;
            }
        } else if out.len() + 1 + word.len() <= MAX_SLUG_CHARS {
            out.push('-');
            out.push_str(&word);
        } else {
            break;
        }
    }

    if out.is_empty() {
        "worktree".to_owned()
    } else {
        out
    }
}

/// Fast local rejection of invalid or option-like worktree/branch names before
/// calling `git check-ref-format --branch` (§5).
///
/// Worktree names become both a directory name and (with optional prefix) a
/// branch name, so path separators and `..` are rejected here as well.
pub fn is_valid_worktree_name(name: &str) -> bool {
    if name.is_empty()
        || name.len() > 128
        || name.starts_with('-')
        || name.starts_with('.')
        || name.ends_with('.')
        || name.ends_with(".lock")
        || name.contains("..")
        || name.contains("@{")
        || name.contains('/')
        || name.contains('\\')
    {
        return false;
    }
    !name.chars().any(|ch| {
        ch.is_control()
            || ch.is_whitespace()
            || matches!(
                ch,
                '~' | '^' | ':' | '?' | '*' | '[' | '<' | '>' | '"' | '|'
            )
    })
}

/// Fast local check for a full branch name (which may contain `/` from a
/// configured `koru.branchPrefix`).
pub fn is_valid_branch_name_local(branch: &str) -> bool {
    if branch.is_empty()
        || branch.len() > 256
        || branch.starts_with('-')
        || branch.starts_with('/')
        || branch.ends_with('/')
        || branch.ends_with('.')
        || branch.ends_with(".lock")
        || branch.contains("//")
        || branch.contains("..")
        || branch.contains("@{")
        || branch == "@"
    {
        return false;
    }
    if branch
        .split('/')
        .any(|seg| seg.is_empty() || seg.starts_with('.') || seg.ends_with(".lock"))
    {
        return false;
    }
    !branch.chars().any(|ch| {
        ch.is_control()
            || ch.is_whitespace()
            || matches!(ch, '~' | '^' | ':' | '?' | '*' | '[' | '\\')
    })
}

/// Pick the first available name: `base`, then `base-2`, `base-3`, … (C6).
pub fn next_available_name(base: &str, mut is_taken: impl FnMut(&str) -> bool) -> String {
    if !is_taken(base) {
        return base.to_owned();
    }
    for n in 2u32..10_000 {
        let candidate = format!("{base}-{n}");
        if !is_taken(&candidate) {
            return candidate;
        }
    }
    format!("{base}-next")
}

/// Normalize a path string for comparison (A5): uniform `/` separators,
/// stripped trailing slashes (except filesystem roots), and optional ASCII
/// lowercasing for Windows.
pub fn normalize_path_for_compare(path: &str, case_insensitive: bool) -> String {
    let mut s = path.replace('\\', "/");
    // Strip Windows extended-length prefix if present.
    if let Some(rest) = s.strip_prefix("//?/") {
        s = rest.to_owned();
    }
    while s.len() > 1 && s.ends_with('/') {
        // Keep drive root like "C:/"
        if s.len() == 3 && s.as_bytes()[1] == b':' {
            break;
        }
        s.pop();
    }
    if case_insensitive {
        s.make_ascii_lowercase();
    }
    s
}

/// Compare two paths reported by Git or sessions (A5).
pub fn paths_equal(a: &str, b: &str, case_insensitive: bool) -> bool {
    normalize_path_for_compare(a, case_insensitive)
        == normalize_path_for_compare(b, case_insensitive)
}

/// Platform default for path comparison (case-insensitive on Windows).
pub const fn platform_case_insensitive() -> bool {
    cfg!(windows)
}

/// Return whether `child` is equal to `parent` or sits inside `parent`.
pub fn path_is_inside(child: &str, parent: &str, case_insensitive: bool) -> bool {
    let c = normalize_path_for_compare(child, case_insensitive);
    let p = normalize_path_for_compare(parent, case_insensitive);
    if c == p {
        return true;
    }
    if p.ends_with('/') {
        c.starts_with(&p)
    } else {
        c.starts_with(&p) && c.as_bytes().get(p.len()) == Some(&b'/')
    }
}

/// Find the index of the most specific path in `candidates` that contains
/// `cwd` (C13: when worktrees nest, a session goes to the most specific one).
pub fn most_specific_containing_path(
    cwd: &str,
    candidates: &[&str],
    case_insensitive: bool,
) -> Option<usize> {
    let mut best: Option<(usize, usize)> = None;
    for (idx, candidate) in candidates.iter().enumerate() {
        if path_is_inside(cwd, candidate, case_insensitive) {
            let norm_len = normalize_path_for_compare(candidate, case_insensitive).len();
            if best.is_none_or(|(_, best_len)| norm_len > best_len) {
                best = Some((idx, norm_len));
            }
        }
    }
    best.map(|(idx, _)| idx)
}
