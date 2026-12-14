// SPDX-License-Identifier: MPL-2.0

use crate::*;

#[test]
fn parses_git_versions_and_checks_minimum() {
    let win = parse_version(b"git version 2.47.1.windows.1\n").unwrap();
    assert_eq!(
        win,
        GitVersion {
            major: 2,
            minor: 47,
            patch: 1
        }
    );
    assert!(win.is_supported());

    let mac = parse_version(b"git version 2.39.3 (Apple Git-146)\n").unwrap();
    assert!(mac.is_supported());

    let floor = parse_version(b"git version 2.36.0\n").unwrap();
    assert!(floor.is_supported());

    let old = parse_version(b"git version 2.35.9\n").unwrap();
    assert!(!old.is_supported());

    let older = parse_version(b"git version 2.28.0.windows.1\n").unwrap();
    assert!(!older.is_supported());
}

#[test]
fn worktree_list_parses_windows_non_ascii_missing_locked_detached_and_unborn() {
    let raw = concat!(
        "worktree D:/projects/koru-mono\0",
        "HEAD 1111111111111111111111111111111111111111\0",
        "branch refs/heads/main\0",
        "\0",
        "worktree D:/projects/koru-mono/.wt/café-日本語\0",
        "HEAD 2222222222222222222222222222222222222222\0",
        "detached\0",
        "locked waiting on review\0",
        "\0",
        "worktree D:/projects/koru-mono/.wt/gone\0",
        "HEAD 3333333333333333333333333333333333333333\0",
        "branch refs/heads/gone\0",
        "prunable gitdir file points to non-existent location\0",
        "\0",
        "worktree D:/projects/koru-mono/.wt/fresh\0",
        "HEAD 0000000000000000000000000000000000000000\0",
        "branch refs/heads/fresh\0",
        "\0",
    );

    let list = parse_worktree_list(raw.as_bytes());
    assert_eq!(list.len(), 4);

    assert_eq!(list[0].path, "D:/projects/koru-mono");
    assert_eq!(
        list[0].head,
        GitWorktreeHead::Branch {
            name: "main".to_owned()
        }
    );
    assert!(!list[0].locked);
    assert!(!list[0].prunable);

    assert_eq!(list[1].path, "D:/projects/koru-mono/.wt/café-日本語");
    assert_eq!(
        list[1].head,
        GitWorktreeHead::Detached {
            oid: "2222222222222222222222222222222222222222".to_owned()
        }
    );
    assert!(list[1].locked);
    assert!(!list[1].prunable);

    assert_eq!(list[2].path, "D:/projects/koru-mono/.wt/gone");
    assert!(list[2].prunable);
    assert!(!list[2].locked);

    assert_eq!(list[3].path, "D:/projects/koru-mono/.wt/fresh");
    assert_eq!(list[3].head, GitWorktreeHead::Unborn);
}

#[test]
fn status_v2_parses_changed_renames_submodules_untracked_and_ignored() {
    let raw = concat!(
        "1 .M N... 100644 100644 100644 aaaa bbbb src/lib.rs\0",
        "1 .M S.M. 160000 160000 160000 cccc dddd docs\0",
        "2 R. N... 100644 100644 100644 eeee ffff R100 new name.rs\0old name.rs\0",
        "u UU N... 100644 100644 100644 100644 1111 2222 3333 conflict.rs\0",
        "? untracked/日本語.txt\0",
        "! local.db\0",
    );

    let report = parse_status_v2(raw.as_bytes());
    assert_eq!(
        report.changed,
        vec!["src/lib.rs", "docs", "new name.rs", "conflict.rs"]
    );
    assert_eq!(report.untracked, vec!["untracked/日本語.txt"]);
    assert_eq!(report.ignored, vec!["local.db"]);
    assert!(report.has_submodule_changes);
    assert_eq!(report.uncommitted_count(), 5);
}

#[test]
fn numstat_z_handles_binary_unicode_and_renames() {
    let raw = concat!(
        "12\t3\tsrc/main.rs\0",
        "-\t-\tassets/logo-日本語.png\0",
        "4\t1\t\0old/file.rs\0new/file.rs\0",
    );
    let stats = parse_numstat(raw.as_bytes());
    assert_eq!(stats.files, 3);
    assert_eq!(stats.added, 16);
    assert_eq!(stats.removed, 4);
    assert_eq!(stats.not_measured, 1);
}

#[test]
fn ls_files_stage_extracts_only_submodule_gitlinks() {
    let raw = concat!(
        "100644 1111111111111111111111111111111111111111 0\tREADME.md\0",
        "160000 2222222222222222222222222222222222222222 0\tdocs\0",
        "160000 3333333333333333333333333333333333333333 0\tvendor/sub mod\0",
    );
    assert_eq!(
        parse_submodule_entries(raw.as_bytes()),
        vec!["docs", "vendor/sub mod"]
    );
}

#[test]
fn koru_config_parses_project_settings_and_worktree_sections() {
    let raw = concat!(
        "koru.worktreefolder\n.worktrees\0",
        "koru.setup\nbash scripts/setup/worktree.sh\0",
        "koru.agent\nclaude\0",
        "koru.branchprefix\nfeat/\0",
        "koruworktree.fix-rail.path\nD:/repo/.wt/fix-rail\0",
        "koruworktree.fix-rail.created\n1700000000000\0",
        "koruworktree.fix-rail.baseref\norigin/main\0",
        "koruworktree.fix-rail.baseoid\n1111111111111111111111111111111111111111\0",
        "koruworktree.fix-rail.profile\nprof-1\0",
        "koruworktree.fix-rail.agent\ncodex\0",
        "koruworktree.fix-rail.model\ngpt-5\0",
        "koruworktree.fix-rail.mode\nagent\0",
        "koruworktree.fix-rail.chat\nchat-123\0",
        "koruworktree.old.name.removed\n1700000001000\0",
    );
    let parsed = parse_koru_config(raw.as_bytes());
    assert_eq!(
        parsed.project.worktree_folder.as_deref(),
        Some(".worktrees")
    );
    assert_eq!(
        parsed.project.setup.as_deref(),
        Some("bash scripts/setup/worktree.sh")
    );
    assert_eq!(parsed.project.agent.as_deref(), Some("claude"));
    assert_eq!(parsed.project.branch_prefix.as_deref(), Some("feat/"));

    let fix = parsed.worktrees.get("fix-rail").unwrap();
    assert_eq!(fix.path.as_deref(), Some("D:/repo/.wt/fix-rail"));
    assert_eq!(fix.created_ms, Some(1700000000000));
    assert_eq!(fix.base_ref.as_deref(), Some("origin/main"));
    assert_eq!(fix.profile.as_deref(), Some("prof-1"));
    assert_eq!(fix.chat.as_deref(), Some("chat-123"));
    assert_eq!(fix.removed_ms, None);

    let old = parsed.worktrees.get("old.name").unwrap();
    assert_eq!(old.removed_ms, Some(1700000001000));
}

#[test]
fn unique_remote_default_requires_exactly_one() {
    let one = b"refs/remotes/origin/HEAD\0refs/remotes/origin/main\n";
    let d = parse_unique_remote_default(one).unwrap();
    assert_eq!(d.remote, "origin");
    assert_eq!(d.branch, "main");
    assert_eq!(d.ref_name, "origin/main");

    let two = concat!(
        "refs/remotes/origin/HEAD\0refs/remotes/origin/main\n",
        "refs/remotes/upstream/HEAD\0refs/remotes/upstream/main\n",
    );
    assert_eq!(parse_unique_remote_default(two.as_bytes()), None);

    let none = b"refs/remotes/origin/HEAD\0\n";
    assert_eq!(parse_unique_remote_default(none), None);
}

#[test]
fn slugify_and_name_validation_reject_option_like_names() {
    assert_eq!(
        slugify_task("Fix the rail highlight"),
        "fix-the-rail-highlight"
    );
    assert_eq!(
        slugify_task("One two three four five six seven"),
        "one-two-three-four-five"
    );
    assert_eq!(slugify_task("   !!!   "), "worktree");

    assert!(!is_valid_worktree_name("-flag"));
    assert!(!is_valid_worktree_name("--upload-pack=evil"));
    assert!(!is_valid_worktree_name("a/b"));
    assert!(!is_valid_worktree_name("a..b"));
    assert!(is_valid_worktree_name("fix-the-rail-highlight"));

    assert!(cmd_check_ref_format_branch("D:/repo", "-bad").is_err());
    assert!(cmd_worktree_add("D:/repo", "-bad", "D:/repo/.wt/x", "origin/main").is_err());
    assert!(cmd_worktree_add("D:/repo", "ok", "D:/repo/.wt/x", "--bad").is_err());

    let taken = |n: &str| n == "fix-rail" || n == "fix-rail-2";
    assert_eq!(next_available_name("fix-rail", taken), "fix-rail-3");
}

#[test]
fn commands_are_hardened_and_bounded() {
    let fetch = cmd_fetch_remote_branch("D:/repo", "origin", "main").unwrap();
    assert_eq!(fetch.kind, GitCallKind::Fetch);
    assert_eq!(fetch.max_output_bytes, MAX_OUTPUT_BYTES);
    assert!(fetch.args.starts_with(&[
        "-c".to_owned(),
        "color.ui=false".to_owned(),
        "-c".to_owned(),
        "core.pager=cat".to_owned(),
    ]));
    assert!(
        fetch
            .args
            .contains(&"+refs/heads/main:refs/remotes/origin/main".to_owned())
    );
    assert!(
        fetch
            .env
            .contains(&("GIT_TERMINAL_PROMPT".to_owned(), "0".to_owned()))
    );
    assert!(!fetch.env.iter().any(|(k, _)| k == "GIT_OPTIONAL_LOCKS"));

    let diff = cmd_diff_numstat("D:/repo", "1111111111111111111111111111111111111111").unwrap();
    assert!(diff.args.contains(&"--no-ext-diff".to_owned()));
    assert!(diff.args.contains(&"--no-textconv".to_owned()));
    assert!(
        diff.env
            .contains(&("GIT_OPTIONAL_LOCKS".to_owned(), "0".to_owned()))
    );

    let rm_clean = cmd_worktree_remove("D:/repo", "D:/repo/.wt/a", false, false).unwrap();
    assert!(!rm_clean.args.contains(&"--force".to_owned()));

    let rm_anyway = cmd_worktree_remove("D:/repo", "D:/repo/.wt/a", true, false).unwrap();
    assert_eq!(rm_anyway.args.iter().filter(|a| *a == "--force").count(), 1);

    let rm_sub = cmd_worktree_remove("D:/repo", "D:/repo/.wt/a", false, true).unwrap();
    assert_eq!(rm_sub.args.iter().filter(|a| *a == "--force").count(), 2);
}

#[test]
fn path_comparison_and_most_specific_nesting() {
    assert!(paths_equal(r"D:\Repo\.wt\Fix\", "d:/repo/.wt/fix", true));
    assert!(!paths_equal("D:/Repo", "d:/repo", false));

    let candidates = ["D:/repo", "D:/repo/.wt/feat", "D:/repo/.wt/feat/sub"];
    assert_eq!(
        most_specific_containing_path(r"d:\repo\.wt\feat\src", &candidates, true),
        Some(1)
    );
    assert_eq!(
        most_specific_containing_path(r"D:\repo\crates", &candidates, true),
        Some(0)
    );
    assert_eq!(
        most_specific_containing_path(r"D:\repo-other\src", &candidates, true),
        None
    );
}

#[test]
fn parses_github_remote_urls_and_git_config() {
    assert_eq!(
        parse_github_remote_url("git@github.com:koruworks/koru.git").as_deref(),
        Some("https://github.com/koruworks/koru")
    );
    assert_eq!(
        parse_github_remote_url("https://github.com/koruworks/koru.git").as_deref(),
        Some("https://github.com/koruworks/koru")
    );
    assert_eq!(
        parse_github_remote_url("ssh://git@github.com:22/koruworks/koru/").as_deref(),
        Some("https://github.com/koruworks/koru")
    );
    assert_eq!(
        parse_github_remote_url("git@gitlab.com:koruworks/koru.git"),
        None
    );

    let cfg = r#"
[core]
    repositoryformatversion = 0
[remote "upstream"]
    url = https://github.com/koruworks/upstream.git
[remote "origin"]
    url = git@github.com:koruworks/koru.git
"#;
    assert_eq!(
        parse_git_config_github_url(cfg).as_deref(),
        Some("https://github.com/koruworks/koru")
    );

    let fallback_cfg = r#"
[remote "upstream"]
    url = https://github.com/koruworks/upstream.git
"#;
    assert_eq!(
        parse_git_config_github_url(fallback_cfg).as_deref(),
        Some("https://github.com/koruworks/upstream")
    );
}
