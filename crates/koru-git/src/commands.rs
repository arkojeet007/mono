// SPDX-License-Identifier: MPL-2.0

//! Hardened `git` command builders (§5, C8, C11, C22).
//!
//! Every command is built as an argument vector, never a shell string, carries
//! `-c color.ui=false -c core.pager=cat` and `GIT_TERMINAL_PROMPT=0`, and puts
//! `GIT_OPTIONAL_LOCKS=0` on read-only operations.

use crate::names::is_valid_branch_name_local;
use crate::runner::{GitCallKind, GitInvocation};

/// `git --version`
pub fn cmd_version() -> GitInvocation {
    GitInvocation::new(
        None,
        vec!["--version".to_owned()],
        GitCallKind::Read,
        "git --version",
    )
}

/// `git rev-parse --path-format=absolute --show-toplevel --git-common-dir`
pub fn cmd_probe_repo(cwd: &str) -> GitInvocation {
    GitInvocation::new(
        Some(cwd.to_owned()),
        vec![
            "rev-parse".to_owned(),
            "--path-format=absolute".to_owned(),
            "--show-toplevel".to_owned(),
            "--git-common-dir".to_owned(),
        ],
        GitCallKind::Read,
        "git rev-parse --show-toplevel --git-common-dir",
    )
}

/// `git rev-parse --absolute-git-dir` (for a worktree or submodule directory).
pub fn cmd_absolute_git_dir(cwd: &str) -> GitInvocation {
    GitInvocation::new(
        Some(cwd.to_owned()),
        vec!["rev-parse".to_owned(), "--absolute-git-dir".to_owned()],
        GitCallKind::Read,
        "git rev-parse --absolute-git-dir",
    )
}

/// `git worktree list --porcelain -z`
pub fn cmd_worktree_list(cwd: &str) -> GitInvocation {
    GitInvocation::new(
        Some(cwd.to_owned()),
        vec![
            "worktree".to_owned(),
            "list".to_owned(),
            "--porcelain".to_owned(),
            "-z".to_owned(),
        ],
        GitCallKind::Read,
        "git worktree list --porcelain -z",
    )
}

/// `git rev-parse --verify --end-of-options <rev>`
///
/// Rejects empty refs or refs containing NUL/control characters.
pub fn cmd_rev_parse_verify(cwd: &str, rev: &str) -> Result<GitInvocation, String> {
    if rev.is_empty() || rev.chars().any(char::is_control) {
        return Err("invalid Git revision".to_owned());
    }
    Ok(GitInvocation::new(
        Some(cwd.to_owned()),
        vec![
            "rev-parse".to_owned(),
            "--verify".to_owned(),
            "--end-of-options".to_owned(),
            rev.to_owned(),
        ],
        GitCallKind::Read,
        "git rev-parse --verify --end-of-options <rev>",
    ))
}

/// `git --git-dir <git_dir> rev-parse --verify --end-of-options HEAD`
pub fn cmd_rev_parse_head_in_git_dir(git_dir: &str) -> GitInvocation {
    GitInvocation::new(
        None,
        vec![
            "--git-dir".to_owned(),
            git_dir.to_owned(),
            "rev-parse".to_owned(),
            "--verify".to_owned(),
            "--end-of-options".to_owned(),
            "HEAD".to_owned(),
        ],
        GitCallKind::Read,
        "git --git-dir <dir> rev-parse --verify HEAD",
    )
}

/// `git check-ref-format --branch <branch>`
///
/// Rejects option-like names (starting with `-`) up front because
/// `check-ref-format` does not treat `--` as end-of-options for `--branch`.
pub fn cmd_check_ref_format_branch(cwd: &str, branch: &str) -> Result<GitInvocation, String> {
    if !is_valid_branch_name_local(branch) {
        return Err("invalid branch name".to_owned());
    }
    Ok(GitInvocation::new(
        Some(cwd.to_owned()),
        vec![
            "check-ref-format".to_owned(),
            "--branch".to_owned(),
            branch.to_owned(),
        ],
        GitCallKind::Read,
        "git check-ref-format --branch <branch>",
    ))
}

/// `git config --file <common_dir>/config -z --get-regexp ^(koru|koruWorktree)\.`
pub fn cmd_config_get_koru(config_file: &str) -> GitInvocation {
    GitInvocation::new(
        None,
        vec![
            "config".to_owned(),
            "--file".to_owned(),
            config_file.to_owned(),
            "-z".to_owned(),
            "--get-regexp".to_owned(),
            r"^(koru|koruWorktree)\.".to_owned(),
        ],
        GitCallKind::Read,
        "git config --file <config> -z --get-regexp",
    )
}

/// `git config --file <common_dir>/config -- <key> <value>`
pub fn cmd_config_set(config_file: &str, key: &str, value: &str) -> Result<GitInvocation, String> {
    if key.is_empty()
        || key.starts_with('-')
        || key.chars().any(char::is_control)
        || value.contains('\0')
    {
        return Err("invalid Git config key or value".to_owned());
    }
    Ok(GitInvocation::new(
        None,
        vec![
            "config".to_owned(),
            "--file".to_owned(),
            config_file.to_owned(),
            "--".to_owned(),
            key.to_owned(),
            value.to_owned(),
        ],
        GitCallKind::ConfigWrite,
        "git config --file <config> -- <key> <value>",
    ))
}

/// `git config --file <common_dir>/config --unset-all -- <key>`
pub fn cmd_config_unset(config_file: &str, key: &str) -> Result<GitInvocation, String> {
    if key.is_empty() || key.starts_with('-') || key.chars().any(char::is_control) {
        return Err("invalid Git config key".to_owned());
    }
    Ok(GitInvocation::new(
        None,
        vec![
            "config".to_owned(),
            "--file".to_owned(),
            config_file.to_owned(),
            "--unset-all".to_owned(),
            "--".to_owned(),
            key.to_owned(),
        ],
        GitCallKind::ConfigWrite,
        "git config --file <config> --unset-all -- <key>",
    ))
}

/// `git for-each-ref --format=%(refname)%00%(symref) refs/remotes/*/HEAD`
pub fn cmd_remote_heads(cwd: &str) -> GitInvocation {
    GitInvocation::new(
        Some(cwd.to_owned()),
        vec![
            "for-each-ref".to_owned(),
            "--format=%(refname)%00%(symref)".to_owned(),
            "refs/remotes/*/HEAD".to_owned(),
        ],
        GitCallKind::Read,
        "git for-each-ref refs/remotes/*/HEAD",
    )
}

/// `git for-each-ref --format=%(refname)%00%(refname:short) refs/heads refs/remotes`
pub fn cmd_list_branches(cwd: &str) -> GitInvocation {
    GitInvocation::new(
        Some(cwd.to_owned()),
        vec![
            "for-each-ref".to_owned(),
            "--format=%(refname)%00%(refname:short)".to_owned(),
            "refs/heads".to_owned(),
            "refs/remotes".to_owned(),
        ],
        GitCallKind::Read,
        "git for-each-ref refs/heads refs/remotes",
    )
}

/// `git fetch --no-tags -- <remote> +refs/heads/<branch>:refs/remotes/<remote>/<branch>` (C11)
///
/// The destination ref is spelled out explicitly so a successful fetch always
/// updates the exact remote-tracking ref Koru creates from, regardless of the
/// repository's configured refspec.
pub fn cmd_fetch_remote_branch(
    cwd: &str,
    remote: &str,
    branch: &str,
) -> Result<GitInvocation, String> {
    if remote.is_empty()
        || remote.starts_with('-')
        || remote.contains('/')
        || remote.chars().any(char::is_control)
        || !is_valid_branch_name_local(branch)
    {
        return Err("invalid remote or branch name".to_owned());
    }
    let refspec = format!("+refs/heads/{branch}:refs/remotes/{remote}/{branch}");
    Ok(GitInvocation::new(
        Some(cwd.to_owned()),
        vec![
            "fetch".to_owned(),
            "--no-tags".to_owned(),
            "--".to_owned(),
            remote.to_owned(),
            refspec,
        ],
        GitCallKind::Fetch,
        "git fetch --no-tags <remote> +refs/heads/<branch>:refs/remotes/<remote>/<branch>",
    ))
}

/// `git worktree add --no-track -b <branch> -- <path> <base_ref>` (C11)
pub fn cmd_worktree_add(
    cwd: &str,
    branch: &str,
    path: &str,
    base_ref: &str,
) -> Result<GitInvocation, String> {
    if !is_valid_branch_name_local(branch) {
        return Err("invalid branch name".to_owned());
    }
    if path.is_empty() || path.contains('\0') {
        return Err("invalid worktree path".to_owned());
    }
    if base_ref.is_empty() || base_ref.starts_with('-') || base_ref.chars().any(char::is_control) {
        return Err("invalid base ref".to_owned());
    }
    Ok(GitInvocation::new(
        Some(cwd.to_owned()),
        vec![
            "worktree".to_owned(),
            "add".to_owned(),
            "--no-track".to_owned(),
            "-b".to_owned(),
            branch.to_owned(),
            "--".to_owned(),
            path.to_owned(),
            base_ref.to_owned(),
        ],
        GitCallKind::WorktreeMutation,
        "git worktree add --no-track -b <branch> -- <path> <base>",
    ))
}

/// `git worktree remove [--force] [--force] -- <path>` (C8)
///
/// `--force` is passed only when the person chose *Remove anyway* or the
/// worktree contains submodules (which Git requires `--force --force` to
/// remove even when clean). Locked and main worktrees are never passed here.
pub fn cmd_worktree_remove(
    cwd: &str,
    path: &str,
    anyway: bool,
    has_submodules: bool,
) -> Result<GitInvocation, String> {
    if path.is_empty() || path.contains('\0') {
        return Err("invalid worktree path".to_owned());
    }
    let mut args = vec!["worktree".to_owned(), "remove".to_owned()];
    if has_submodules {
        args.push("--force".to_owned());
        args.push("--force".to_owned());
    } else if anyway {
        args.push("--force".to_owned());
    }
    args.push("--".to_owned());
    args.push(path.to_owned());
    Ok(GitInvocation::new(
        Some(cwd.to_owned()),
        args,
        GitCallKind::WorktreeMutation,
        "git worktree remove <path>",
    ))
}

/// `git branch -D -- <branch>` (called only after C8's reachability check passes).
pub fn cmd_delete_branch(cwd: &str, branch: &str) -> Result<GitInvocation, String> {
    if !is_valid_branch_name_local(branch) {
        return Err("invalid branch name".to_owned());
    }
    Ok(GitInvocation::new(
        Some(cwd.to_owned()),
        vec![
            "branch".to_owned(),
            "-D".to_owned(),
            "--".to_owned(),
            branch.to_owned(),
        ],
        GitCallKind::ConfigWrite,
        "git branch -D -- <branch>",
    ))
}

/// `git merge-base <a_oid> <b_oid>`
pub fn cmd_merge_base(cwd: &str, a_oid: &str, b_oid: &str) -> Result<GitInvocation, String> {
    if !is_hex_oid(a_oid) || !is_hex_oid(b_oid) {
        return Err("expected resolved commit object id".to_owned());
    }
    Ok(GitInvocation::new(
        Some(cwd.to_owned()),
        vec!["merge-base".to_owned(), a_oid.to_owned(), b_oid.to_owned()],
        GitCallKind::Read,
        "git merge-base <oid> <oid>",
    ))
}

/// `git diff --no-ext-diff --no-textconv --numstat -z <base_oid> --` (§5, C21)
pub fn cmd_diff_numstat(cwd: &str, base_oid: &str) -> Result<GitInvocation, String> {
    if !is_hex_oid(base_oid) {
        return Err("expected resolved commit object id".to_owned());
    }
    Ok(GitInvocation::new(
        Some(cwd.to_owned()),
        vec![
            "diff".to_owned(),
            "--no-ext-diff".to_owned(),
            "--no-textconv".to_owned(),
            "--numstat".to_owned(),
            "-z".to_owned(),
            base_oid.to_owned(),
            "--".to_owned(),
        ],
        GitCallKind::Read,
        "git diff --no-ext-diff --no-textconv --numstat -z <oid> --",
    ))
}

/// `git status --porcelain=v2 -z --untracked-files=all [--ignored=matching]`
pub fn cmd_status_porcelain(cwd: &str, include_ignored: bool) -> GitInvocation {
    let mut args = vec![
        "status".to_owned(),
        "--porcelain=v2".to_owned(),
        "-z".to_owned(),
        "--untracked-files=all".to_owned(),
    ];
    if include_ignored {
        args.push("--ignored=matching".to_owned());
    }
    GitInvocation::new(
        Some(cwd.to_owned()),
        args,
        GitCallKind::Read,
        if include_ignored {
            "git status --porcelain=v2 -z --untracked-files=all --ignored=matching"
        } else {
            "git status --porcelain=v2 -z --untracked-files=all"
        },
    )
}

/// `git rev-list --count HEAD --not --remotes`
pub fn cmd_unpushed_count(cwd: &str) -> GitInvocation {
    GitInvocation::new(
        Some(cwd.to_owned()),
        vec![
            "rev-list".to_owned(),
            "--count".to_owned(),
            "HEAD".to_owned(),
            "--not".to_owned(),
            "--remotes".to_owned(),
        ],
        GitCallKind::Read,
        "git rev-list --count HEAD --not --remotes",
    )
}

/// `git rev-list -n 1 HEAD --not --branches --remotes`
///
/// Used when a worktree's `HEAD` is detached to detect commits on no branch
/// and no remote-tracking ref (C8).
pub fn cmd_detached_unpublished(cwd: &str) -> GitInvocation {
    GitInvocation::new(
        Some(cwd.to_owned()),
        vec![
            "rev-list".to_owned(),
            "-n".to_owned(),
            "1".to_owned(),
            "HEAD".to_owned(),
            "--not".to_owned(),
            "--branches".to_owned(),
            "--remotes".to_owned(),
        ],
        GitCallKind::Read,
        "git rev-list -n 1 HEAD --not --branches --remotes",
    )
}

/// `git --git-dir <git_dir> rev-list -n 1 [HEAD] --exclude=refs/remotes/* --all --not --remotes`
///
/// Detects any commit reachable from `HEAD` or any local ref (branches, tags,
/// stash, etc.) in a submodule repository that no remote-tracking ref has (C8, §7).
pub fn cmd_submodule_unpublished(git_dir: &str, include_head: bool) -> GitInvocation {
    let mut args = vec![
        "--git-dir".to_owned(),
        git_dir.to_owned(),
        "rev-list".to_owned(),
        "-n".to_owned(),
        "1".to_owned(),
    ];
    if include_head {
        args.push("HEAD".to_owned());
    }
    args.push("--exclude=refs/remotes/*".to_owned());
    args.push("--all".to_owned());
    args.push("--not".to_owned());
    args.push("--remotes".to_owned());
    GitInvocation::new(
        None,
        args,
        GitCallKind::Read,
        "git --git-dir <dir> rev-list -n 1 --exclude=refs/remotes/* --all --not --remotes",
    )
}

/// `git rev-list -n 1 refs/heads/<branch> --not --remotes --exclude=refs/heads/<escaped> --branches`
///
/// Checks whether `<branch>` holds any commit that is not on a remote-tracking
/// ref or another local branch (C8: *Delete branch too*).
pub fn cmd_branch_unpublished(cwd: &str, branch: &str) -> Result<GitInvocation, String> {
    if !is_valid_branch_name_local(branch) {
        return Err("invalid branch name".to_owned());
    }
    let full_ref = format!("refs/heads/{branch}");
    let escaped = escape_git_glob(&full_ref);
    Ok(GitInvocation::new(
        Some(cwd.to_owned()),
        vec![
            "rev-list".to_owned(),
            "-n".to_owned(),
            "1".to_owned(),
            full_ref,
            "--not".to_owned(),
            "--remotes".to_owned(),
            format!("--exclude={escaped}"),
            "--branches".to_owned(),
        ],
        GitCallKind::Read,
        "git rev-list -n 1 refs/heads/<branch> --not --remotes --exclude=<branch> --branches",
    ))
}

/// `git ls-tree -r --format=%(objecttype) <rev>`
///
/// One short line per file `rev` holds, so the lines can be counted without
/// reading a name: the total a checkout's progress is measured against.
/// `--format` is Git 2.36, the oldest Git Koru Projects runs on.
pub fn cmd_count_tree_files(cwd: &str, rev: &str) -> Result<GitInvocation, String> {
    if rev.is_empty() || rev.starts_with('-') || rev.chars().any(char::is_control) {
        return Err("invalid revision".to_owned());
    }
    Ok(GitInvocation::new(
        Some(cwd.to_owned()),
        vec![
            "ls-tree".to_owned(),
            "-r".to_owned(),
            "--format=%(objecttype)".to_owned(),
            rev.to_owned(),
        ],
        GitCallKind::Read,
        "git ls-tree -r --format=%(objecttype) <rev>",
    ))
}

/// `git ls-files --stage -z`
///
/// Used during removal checks to find every registered submodule entry (mode
/// `160000`) in a worktree or nested submodule (C8, §7).
pub fn cmd_ls_files_stage(cwd: &str) -> GitInvocation {
    GitInvocation::new(
        Some(cwd.to_owned()),
        vec!["ls-files".to_owned(), "--stage".to_owned(), "-z".to_owned()],
        GitCallKind::Read,
        "git ls-files --stage -z",
    )
}

fn is_hex_oid(s: &str) -> bool {
    let len = s.len();
    (len == 40 || len == 64) && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn escape_git_glob(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        if matches!(ch, '\\' | '*' | '?' | '[') {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}
