// SPDX-License-Identifier: MPL-2.0

use super::*;
use std::ffi::OsStr;

fn parse(args: &[&str], token: Option<&str>) -> Result<Command, ()> {
    invocation(args.iter().map(OsString::from), token.map(OsString::from))
}

#[test]
fn neither_arbitrary_arguments_nor_anonymous_servers_can_run() {
    for args in [
        &[][..],
        &["sh"],
        &["--version", "extra"],
        &["--app-server", "0"],
        &["--app-server", "1", "-c", "setting"],
        &["--app-server", "localhost"],
    ] {
        assert!(parse(args, Some("sentinel")).is_err());
    }
    assert!(parse(&["--app-server", "1234"], None).is_err());
}

#[test]
fn acp_probe_is_closed_to_other_programs_credentials_and_arguments() {
    for kind in ["claude", "opencode", "kimi", "grok", "devin", "antigravity"] {
        assert!(parse(&["--probe-acp", kind], Some("token")).is_err());
        assert!(parse(&["--probe-acp", kind, "--extra"], None).is_err());
        let cmd = parse(&["--probe-acp", kind], None).unwrap();
        assert!(std::path::Path::new(cmd.get_program()).starts_with("/cli"));
    }
    for kind in ["sh", "../node", "codex", ""] {
        assert!(parse(&["--probe-acp", kind], None).is_err())
    }
}

#[test]
fn no_workspace_tools_preserves_provider_restrictions() {
    assert!(parse(&["--no-workspace-tools"], Some("sentinel")).is_err());
    assert!(parse(&["--no-workspace-tools", "4000"], None).is_err());
    let command = parse(&["--no-workspace-tools"], None).unwrap();
    let args = command.get_args().collect::<Vec<_>>();
    for required in [
        "mcp_servers={}",
        "features.multi_agent=false",
        "features.shell_tool=false",
    ] {
        assert!(args.contains(&OsStr::new(required)));
    }
    assert!(
        !args
            .iter()
            .any(|a| a.to_string_lossy().contains("koru_run"))
    );
}

#[test]
fn the_probe_has_no_bearer_and_the_session_keeps_it_out_of_argv() {
    let token = OsStr::new(koru_env::name::KORU_RUN_MCP_TOKEN);
    let probe = parse(&["--version"], Some("sentinel")).unwrap();
    assert_eq!(probe.get_program(), "/usr/libexec/koru-codex");
    assert_eq!(probe.get_args().collect::<Vec<_>>(), ["--version"]);
    assert!(probe.get_envs().all(|(key, _)| key != token));
    let cli = parse(&["--app-server", "1234"], Some("sentinel")).unwrap();
    assert!(
        cli.get_envs()
            .any(|(k, v)| k == token && v == Some(OsStr::new("sentinel")))
    );
    let args = cli.get_args().collect::<Vec<_>>();
    assert!(
        args.iter()
            .all(|s| !s.to_string_lossy().contains("sentinel"))
    );
    assert!(args.contains(&OsStr::new("web_search='live'")));
    assert!(args.contains(&OsStr::new("features.shell_tool=false")));
    assert!(args.contains(&OsStr::new(
        "mcp_servers.koru_run.url='http://127.0.0.1:1234/mcp'"
    )));
}
