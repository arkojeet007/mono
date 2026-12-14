// SPDX-License-Identifier: MPL-2.0

//! Parsers for Git's machine-readable outputs (§5, §6, §8, §13).

use std::collections::BTreeMap;

use crate::runner::MIN_GIT_VERSION;

/// Parsed `git --version` number.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct GitVersion {
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
}

impl GitVersion {
    pub fn is_supported(self) -> bool {
        (self.major, self.minor, self.patch) >= MIN_GIT_VERSION
    }
}

impl std::fmt::Display for GitVersion {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

/// Parse `git --version` output, e.g. `git version 2.47.1.windows.1` or
/// `git version 2.39.3 (Apple Git-146)`.
pub fn parse_version(bytes: &[u8]) -> Option<GitVersion> {
    let text = std::str::from_utf8(bytes).ok()?;
    let mut nums = Vec::new();
    for token in text.split_whitespace() {
        let candidate = token.trim_matches(|c: char| !c.is_ascii_digit() && c != '.');
        let parts: Vec<&str> = candidate.split('.').collect();
        if parts.len() >= 2
            && let (Ok(major), Ok(minor)) = (parts[0].parse::<u32>(), parts[1].parse::<u32>())
        {
            let patch = parts
                .get(2)
                .and_then(|p| p.parse::<u32>().ok())
                .unwrap_or(0);
            nums.push(GitVersion {
                major,
                minor,
                patch,
            });
            break;
        }
    }
    nums.into_iter().next()
}

/// Result of `git rev-parse --path-format=absolute --show-toplevel --git-common-dir`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RepoProbe {
    pub toplevel: String,
    pub common_dir: String,
}

pub fn parse_repo_probe(bytes: &[u8]) -> Option<RepoProbe> {
    let text = std::str::from_utf8(bytes).ok()?;
    let mut lines = text.lines().map(str::trim).filter(|l| !l.is_empty());
    let toplevel = lines.next()?.to_owned();
    let common_dir = lines.next()?.to_owned();
    Some(RepoProbe {
        toplevel,
        common_dir,
    })
}

/// Head state of a worktree from `git worktree list --porcelain -z`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GitWorktreeHead {
    Branch { name: String },
    Detached { oid: String },
    Unborn,
}

/// One entry from `git worktree list --porcelain -z`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitWorktreeEntry {
    pub path: String,
    pub head: GitWorktreeHead,
    pub bare: bool,
    pub locked: bool,
    pub prunable: bool,
}

/// Parse `git worktree list --porcelain -z`.
pub fn parse_worktree_list(bytes: &[u8]) -> Vec<GitWorktreeEntry> {
    let mut entries = Vec::new();
    let mut path: Option<String> = None;
    let mut head_oid: Option<String> = None;
    let mut branch: Option<String> = None;
    let mut detached = false;
    let mut unborn = false;
    let mut bare = false;
    let mut locked = false;
    let mut prunable = false;

    let flush = |entries: &mut Vec<GitWorktreeEntry>,
                 path: &mut Option<String>,
                 head_oid: &mut Option<String>,
                 branch: &mut Option<String>,
                 detached: &mut bool,
                 unborn: &mut bool,
                 bare: &mut bool,
                 locked: &mut bool,
                 prunable: &mut bool| {
        if let Some(wt_path) = path.take() {
            let oid = head_oid.take();
            let br = branch.take();
            let is_zero_oid = oid
                .as_deref()
                .is_some_and(|o| !o.is_empty() && o.bytes().all(|b| b == b'0'));
            let head = if *unborn || is_zero_oid {
                GitWorktreeHead::Unborn
            } else if let Some(name) = br {
                GitWorktreeHead::Branch { name }
            } else if *detached || oid.is_some() {
                GitWorktreeHead::Detached {
                    oid: oid.unwrap_or_default(),
                }
            } else {
                GitWorktreeHead::Unborn
            };
            entries.push(GitWorktreeEntry {
                path: wt_path,
                head,
                bare: *bare,
                locked: *locked,
                prunable: *prunable,
            });
        }
        *head_oid = None;
        *branch = None;
        *detached = false;
        *unborn = false;
        *bare = false;
        *locked = false;
        *prunable = false;
    };

    for raw in bytes.split(|&b| b == 0) {
        if raw.is_empty() {
            flush(
                &mut entries,
                &mut path,
                &mut head_oid,
                &mut branch,
                &mut detached,
                &mut unborn,
                &mut bare,
                &mut locked,
                &mut prunable,
            );
            continue;
        }
        let token = String::from_utf8_lossy(raw);
        if let Some(rest) = token.strip_prefix("worktree ") {
            // If a previous block didn't have a blank separator, flush it first.
            if path.is_some() {
                flush(
                    &mut entries,
                    &mut path,
                    &mut head_oid,
                    &mut branch,
                    &mut detached,
                    &mut unborn,
                    &mut bare,
                    &mut locked,
                    &mut prunable,
                );
            }
            path = Some(rest.to_owned());
        } else if let Some(rest) = token.strip_prefix("HEAD ") {
            head_oid = Some(rest.to_owned());
        } else if let Some(rest) = token.strip_prefix("branch ") {
            let name = rest.strip_prefix("refs/heads/").unwrap_or(rest).to_owned();
            branch = Some(name);
        } else if token == "detached" {
            detached = true;
        } else if token == "unborn" {
            unborn = true;
        } else if token == "bare" {
            bare = true;
        } else if token == "locked" || token.starts_with("locked ") {
            locked = true;
        } else if token == "prunable" || token.starts_with("prunable ") {
            prunable = true;
        }
    }

    flush(
        &mut entries,
        &mut path,
        &mut head_oid,
        &mut branch,
        &mut detached,
        &mut unborn,
        &mut bare,
        &mut locked,
        &mut prunable,
    );

    entries
}

/// Parsed `git status --porcelain=v2 -z` report.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StatusReport {
    /// Tracked modified, staged, renamed, unmerged or dirty-submodule paths.
    pub changed: Vec<String>,
    /// Untracked paths (`?`).
    pub untracked: Vec<String>,
    /// Ignored paths (`!`).
    pub ignored: Vec<String>,
    /// Whether any entry represents a submodule with dirty commit/worktree/untracked state.
    pub has_submodule_changes: bool,
}

impl StatusReport {
    pub fn uncommitted_count(&self) -> usize {
        self.changed.len() + self.untracked.len()
    }
}

/// Parse `git status --porcelain=v2 -z`.
pub fn parse_status_v2(bytes: &[u8]) -> StatusReport {
    let mut report = StatusReport::default();
    let tokens: Vec<&[u8]> = bytes.split(|&b| b == 0).collect();
    let mut i = 0;

    while i < tokens.len() {
        let raw = tokens[i];
        i += 1;
        if raw.is_empty() {
            continue;
        }
        let line = String::from_utf8_lossy(raw);
        if let Some(rest) = line.strip_prefix("1 ") {
            // 1 <XY> <sub> <mH> <mI> <mW> <hH> <hI> <path>
            if let Some((sub, path)) = parse_porcelain_v2_fields(rest, 7) {
                if is_dirty_submodule(sub) {
                    report.has_submodule_changes = true;
                }
                report.changed.push(path.to_owned());
            }
        } else if let Some(rest) = line.strip_prefix("2 ") {
            // 2 <XY> <sub> <mH> <mI> <mW> <hH> <hI> <X><score> <path>\0<origPath>
            if let Some((sub, path)) = parse_porcelain_v2_fields(rest, 8) {
                if is_dirty_submodule(sub) {
                    report.has_submodule_changes = true;
                }
                report.changed.push(path.to_owned());
            }
            // Skip the following <origPath> NUL-terminated token.
            if i < tokens.len() {
                i += 1;
            }
        } else if let Some(rest) = line.strip_prefix("u ") {
            // u <XY> <sub> <m1> <m2> <m3> <mW> <h1> <h2> <h3> <path>
            if let Some((sub, path)) = parse_porcelain_v2_fields(rest, 9) {
                if is_dirty_submodule(sub) {
                    report.has_submodule_changes = true;
                }
                report.changed.push(path.to_owned());
            }
        } else if let Some(rest) = line.strip_prefix("? ") {
            report.untracked.push(rest.to_owned());
        } else if let Some(rest) = line.strip_prefix("! ") {
            report.ignored.push(rest.to_owned());
        }
    }

    report
}

/// Extract the `<sub>` field (field index 1 after `<XY>`) and the path (after
/// `space_fields` space-separated metadata tokens).
fn parse_porcelain_v2_fields(rest: &str, space_fields: usize) -> Option<(&str, &str)> {
    let mut start = 0;
    let mut sub = "";
    for field_idx in 0..space_fields {
        let rel = rest[start..].find(' ')?;
        let token = &rest[start..start + rel];
        if field_idx == 1 {
            sub = token;
        }
        start += rel + 1;
    }
    Some((sub, &rest[start..]))
}

fn is_dirty_submodule(sub: &str) -> bool {
    sub.starts_with('S') && sub.as_bytes().get(1..4).is_some_and(|b| b != b"...")
}

/// Parsed `git diff --numstat -z` summary (C21).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NumstatReport {
    pub files: u32,
    pub added: u64,
    pub removed: u64,
    /// Binary or otherwise unmeasured files (`-\t-\t`).
    pub not_measured: u32,
}

/// Parse `git diff --no-ext-diff --no-textconv --numstat -z`.
pub fn parse_numstat(bytes: &[u8]) -> NumstatReport {
    let mut report = NumstatReport::default();
    let tokens: Vec<&[u8]> = bytes.split(|&b| b == 0).collect();
    let mut i = 0;

    while i < tokens.len() {
        let raw = tokens[i];
        i += 1;
        if raw.is_empty() {
            continue;
        }
        let line = String::from_utf8_lossy(raw);
        let mut parts = line.splitn(3, '\t');
        let (Some(add_s), Some(rem_s), Some(path_s)) = (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        // In `-z` mode, a rename/copy has an empty path after the second tab
        // followed by two NUL-terminated tokens: `<orig>\0<new>\0`.
        if path_s.is_empty() {
            i = (i + 2).min(tokens.len());
        }
        report.files = report.files.saturating_add(1);
        if add_s == "-" || rem_s == "-" {
            report.not_measured = report.not_measured.saturating_add(1);
        } else if let (Ok(a), Ok(r)) = (add_s.parse::<u64>(), rem_s.parse::<u64>()) {
            report.added = report.added.saturating_add(a);
            report.removed = report.removed.saturating_add(r);
        } else {
            report.not_measured = report.not_measured.saturating_add(1);
        }
    }

    report
}

/// Parse `git ls-files --stage -z` and return paths of mode `160000` (submodule
/// gitlink entries).
pub fn parse_submodule_entries(bytes: &[u8]) -> Vec<String> {
    let mut out = Vec::new();
    for raw in bytes.split(|&b| b == 0) {
        if raw.is_empty() {
            continue;
        }
        let line = String::from_utf8_lossy(raw);
        if let Some((meta, path)) = line.split_once('\t')
            && meta.starts_with("160000 ")
            && !path.is_empty()
        {
            out.push(path.to_owned());
        }
    }
    out
}

/// Project-level Koru settings in local Git config (`koru.*`, §6).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProjectGitConfig {
    pub worktree_folder: Option<String>,
    pub setup: Option<String>,
    pub agent: Option<String>,
    pub branch_prefix: Option<String>,
}

/// One `koruWorktree.<name>.*` section in local Git config (§6).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WorktreeGitRecord {
    pub name: String,
    pub path: Option<String>,
    pub created_ms: Option<i64>,
    pub base_ref: Option<String>,
    pub base_oid: Option<String>,
    pub profile: Option<String>,
    pub agent: Option<String>,
    pub model: Option<String>,
    pub mode: Option<String>,
    pub chat: Option<String>,
    pub removed_ms: Option<i64>,
}

/// Parsed Koru sections from `git config --file <common>/config -z --get-regexp`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct KoruGitConfig {
    pub project: ProjectGitConfig,
    pub worktrees: BTreeMap<String, WorktreeGitRecord>,
}

/// Parse `git config -z --get-regexp ^(koru|koruWorktree)\.` output.
pub fn parse_koru_config(bytes: &[u8]) -> KoruGitConfig {
    let mut config = KoruGitConfig::default();

    for entry in bytes.split(|&b| b == 0) {
        if entry.is_empty() {
            continue;
        }
        let (key_bytes, val_bytes) = match entry.iter().position(|&b| b == b'\n') {
            Some(pos) => (&entry[..pos], &entry[pos + 1..]),
            None => (entry, &[][..]),
        };
        let key = String::from_utf8_lossy(key_bytes);
        let value = String::from_utf8_lossy(val_bytes).into_owned();

        let Some(first_dot) = key.find('.') else {
            continue;
        };
        let section = &key[..first_dot];
        let rest = &key[first_dot + 1..];

        if section.eq_ignore_ascii_case("koru") && !rest.contains('.') {
            match rest.to_ascii_lowercase().as_str() {
                "worktreefolder" => config.project.worktree_folder = non_empty(value),
                "setup" => config.project.setup = non_empty(value),
                "agent" => config.project.agent = non_empty(value),
                "branchprefix" => config.project.branch_prefix = non_empty(value),
                _ => {}
            }
        } else if section.eq_ignore_ascii_case("koruworktree")
            && let Some(last_dot) = rest.rfind('.')
        {
            let subsection = &rest[..last_dot];
            let field = &rest[last_dot + 1..];
            if subsection.is_empty() {
                continue;
            }
            let rec = config
                .worktrees
                .entry(subsection.to_owned())
                .or_insert_with(|| WorktreeGitRecord {
                    name: subsection.to_owned(),
                    ..Default::default()
                });
            match field.to_ascii_lowercase().as_str() {
                "path" => rec.path = non_empty(value),
                "created" => rec.created_ms = value.trim().parse::<i64>().ok(),
                "baseref" => rec.base_ref = non_empty(value),
                "baseoid" => rec.base_oid = non_empty(value),
                "profile" => rec.profile = non_empty(value),
                "agent" => rec.agent = non_empty(value),
                "model" => rec.model = non_empty(value),
                "mode" => rec.mode = non_empty(value),
                "chat" => rec.chat = non_empty(value),
                "removed" => rec.removed_ms = value.trim().parse::<i64>().ok(),
                _ => {}
            }
        }
    }

    config
}

fn non_empty(s: String) -> Option<String> {
    if s.is_empty() { None } else { Some(s) }
}

/// A remote's declared default branch (`refs/remotes/<remote>/HEAD`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteDefault {
    pub remote: String,
    pub branch: String,
    /// Short name, e.g. `origin/main`.
    pub ref_name: String,
    /// Full ref, e.g. `refs/remotes/origin/main`.
    pub full_ref: String,
}

/// Parse `git for-each-ref --format=%(refname)%00%(symref) refs/remotes/*/HEAD`.
///
/// Returns `Some` only when **exactly one** remote declares a default branch
/// (TECHNICAL.final §8, Q3).
pub fn parse_unique_remote_default(bytes: &[u8]) -> Option<RemoteDefault> {
    let text = std::str::from_utf8(bytes).ok()?;
    let mut found = Vec::new();
    for line in text.lines() {
        let line = line.trim_end_matches('\r');
        if line.is_empty() {
            continue;
        }
        let Some((refname, symref)) = line.split_once('\0') else {
            continue;
        };
        if symref.is_empty() {
            continue;
        }
        let Some(after_remotes) = refname.strip_prefix("refs/remotes/") else {
            continue;
        };
        let Some(remote) = after_remotes.strip_suffix("/HEAD") else {
            continue;
        };
        let prefix = format!("refs/remotes/{remote}/");
        let Some(branch) = symref.strip_prefix(&prefix) else {
            continue;
        };
        if !branch.is_empty() {
            found.push(RemoteDefault {
                remote: remote.to_owned(),
                branch: branch.to_owned(),
                ref_name: format!("{remote}/{branch}"),
                full_ref: symref.to_owned(),
            });
        }
    }
    if found.len() == 1 {
        found.into_iter().next()
    } else {
        None
    }
}

/// One candidate base branch returned by `cmd_list_branches`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BranchRef {
    pub full_ref: String,
    pub short_name: String,
    pub remote: Option<(String, String)>,
}

/// Parse `git for-each-ref --format=%(refname)%00%(refname:short) refs/heads refs/remotes`.
pub fn parse_branch_refs(bytes: &[u8]) -> Vec<BranchRef> {
    let text = String::from_utf8_lossy(bytes);
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim_end_matches('\r');
        if line.is_empty() {
            continue;
        }
        let Some((full_ref, short_name)) = line.split_once('\0') else {
            continue;
        };
        if full_ref.ends_with("/HEAD") {
            continue;
        }
        let remote = full_ref.strip_prefix("refs/remotes/").and_then(|rest| {
            let (r, b) = rest.split_once('/')?;
            Some((r.to_owned(), b.to_owned()))
        });
        out.push(BranchRef {
            full_ref: full_ref.to_owned(),
            short_name: short_name.to_owned(),
            remote,
        });
    }
    out
}

/// Parse `git rev-list --count ...` stdout.
pub fn parse_u32_count(bytes: &[u8]) -> Option<u32> {
    std::str::from_utf8(bytes).ok()?.trim().parse::<u32>().ok()
}

/// Convert a Git remote URL pointing at `github.com` into a clean HTTPS
/// repository URL (`https://github.com/<owner>/<repo>`).
///
/// Supports SCP-style (`git@github.com:owner/repo.git`), `ssh://`, `https://`,
/// `http://`, and `git://` remotes. Returns `None` for non-GitHub hosts or
/// malformed URLs.
pub fn parse_github_remote_url(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().any(char::is_whitespace) {
        return None;
    }
    let path_part = if let Some(rest) = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("http://"))
        .or_else(|| trimmed.strip_prefix("ssh://"))
        .or_else(|| trimmed.strip_prefix("git://"))
    {
        let (authority, path) = rest.split_once('/')?;
        let host_port = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
        let host = host_port.split_once(':').map_or(host_port, |(h, _)| h);
        if !host.eq_ignore_ascii_case("github.com") {
            return None;
        }
        path
    } else if let Some((left, path)) = trimmed.split_once(':') {
        // SCP-style: `[user@]github.com:owner/repo[.git]`
        let host = left.rsplit_once('@').map_or(left, |(_, h)| h);
        if !host.eq_ignore_ascii_case("github.com") {
            return None;
        }
        path
    } else {
        return None;
    };

    let clean = path_part.trim_start_matches('/').trim_end_matches('/');
    let clean = clean.strip_suffix(".git").unwrap_or(clean);
    let mut segments = clean.split('/');
    let owner = segments.next()?;
    let repo = segments.next()?;
    if segments.next().is_some()
        || owner.is_empty()
        || repo.is_empty()
        || owner.contains(['?', '#', '\\'])
        || repo.contains(['?', '#', '\\'])
    {
        return None;
    }
    Some(format!("https://github.com/{owner}/{repo}"))
}

/// Extract a GitHub repository HTTPS URL from the text of a `.git/config` file.
///
/// Prefers `[remote "origin"]` when present and pointing at GitHub; otherwise
/// falls back to the first `[remote "..."]` section whose `url` targets GitHub.
pub fn parse_git_config_github_url(config_text: &str) -> Option<String> {
    let mut current_remote: Option<&str> = None;
    let mut fallback: Option<String> = None;
    for raw_line in config_text.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if let Some(section) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            let section = section.trim();
            current_remote = section
                .strip_prefix("remote ")
                .map(str::trim)
                .and_then(|rest| rest.strip_prefix('"')?.strip_suffix('"'));
            continue;
        }
        let Some(remote_name) = current_remote else {
            continue;
        };
        if let Some((key, value)) = line.split_once('=')
            && key.trim().eq_ignore_ascii_case("url")
            && let Some(url) = parse_github_remote_url(value)
        {
            if remote_name == "origin" {
                return Some(url);
            }
            if fallback.is_none() {
                fallback = Some(url);
            }
        }
    }
    fallback
}
