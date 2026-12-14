# Connect Claude Desktop to Koru

Claude Desktop can launch Koru's local MCP bridge directly over stdio.

## Prepare Koru

From the repository root, build Koru and verify the bridge against an isolated
Store root:

```bat
koru.bat run-all --mcp
```

Leave Koru Store running. `run-all --mcp` builds and checks the bridge; it does
not keep an MCP stdio process running. Claude must own that child process.

## Claude Code, Codex and Gemini

The command-line agents register the bridge in one step, from the repository
root:

```bat
koru.bat mcp-add
```

(`./koru.sh mcp-add` on macOS and Linux.) It builds `koru-mcp`, then
registers `<repo>\target\debug\koru-mcp.exe serve --stdio` — with `--root`
added when `KORU_ROOT` is set, so the bridge serves the same store the
window shows — with every one of Claude Code, Codex and Gemini that is on
PATH (`claude mcp add`, `codex mcp add`, `gemini mcp add`), and skips the
ones that are not. User scope is deliberate where the CLI has one: Claude's
and Gemini's default scope ties a server to the directory the command ran
in, and a session started anywhere else — a terminal inside Koru, say — does
not list it. Grok, Kimi, Copilot and Muse are not touched: each has its own
MCP settings, and the command to paste there is the one the Welcome page's
*Manage documents over MCP* row copies. Give a name to register it as something else —
`koru.bat mcp-add mcp_test` — and take it away again with
`koru.bat mcp-remove [name]`. Koru Store has to be running for the tools to
answer; `claude mcp list` shows what is registered.

Run `mcp-add` again after changing Koru: the build is part of the verb, so the
registered bridge is always this checkout's latest. A Claude Code session that
is already open keeps the bridge it started; open a new session, or ask it to
reconnect with `/mcp`, to get the rebuilt one.

## Isolated Windows development stacks

The same verbs exist as `./koru.sh root`, `root-open` and `root-stop` on macOS
and Linux, with the same arguments and registration name.

`koru.bat root [path]` always builds `koru`, `koru-agent` and `koru-mcp`
together before launching. Runtime chats use that sibling bridge. Add `--mcp`
to also register it with external Claude Code, Codex and Gemini clients on PATH:

```bat
koru.bat root --mcp
koru.bat root "D:\Koru test" --mcp
```

The flag may come before or after the path. The default root is `KORU_ROOT`,
or `<repo>\.dev-data\root-mode` when unset. All processes and registrations
receive the same resolved absolute root. `root-open [path]` opens another
window on a running root; `root-stop [path]` stops its services.

The registration is named `koru_<full-git-branch>`, replacing each character
other than letters, digits, `_` and `-` with `_`: `sliechti/a2ui` registers as
`koru_sliechti_a2ui`. Detached HEAD uses the checkout directory name and short
commit ID instead. Names can collide after sanitizing; choose a different name
with `mcp-add [name]` and set `KORU_ROOT` explicitly if needed. `mcp-add` still
defaults to `koru`. These Windows commands honor `CARGO_TARGET_DIR` and use its
`debug` directory for both building and registration.

Running the command again refreshes the registration with the current bridge
and root. When Claude reports that this exact name already exists in its user
config, the launcher removes only that named user entry and adds it again.
Other Claude failures leave the existing entry alone. If replacement fails
after removal, the command reports that the entry may be missing and asks you
to retry.

If an installed client rejects registration, the command names that client
and fails before launching. Successful registrations in other clients are
retained. Already open client sessions must reconnect or restart to use the
rebuilt bridge.

Unknown options are rejected before setup or process changes. `--mcp` is an
option even when quoted; to name a literal directory `--mcp`, use `.\--mcp`.

## Serve fewer tools

The bridge serves every Koru tool by default (39 tools, about 10,600 tokens of
context at the start of a session). If an agent only needs some of them, add
`--toolsets` with the groups it needs after `serve --stdio`:

```bat
claude mcp add --scope user koru -- <repo>\target\debug\koru-mcp.exe serve --stdio --toolsets docs,tasks
```

The toolsets are `docs` (documents: find, read, create, edit, images,
extraction), `files`, `versions` (saved versions), `tasks` (list tasks, and
complete, reopen, re-date or re-prioritize one — on its own, without `docs`),
`chat` (read-only Koru AI chats), `mini-apps` (native task and document mini
apps), `routines` (read-only Bot routine list), `memory` (read-only Bot memory
and seen lists), and `bots` (list, create, and message Bots, list and read
their conversations); `core` (`get_documentation` and `list_workspaces`) is
always on. A tool from a group that is left out is not listed, and if the agent
calls it anyway the call comes back as an error result the agent reads, naming
the group and the `--toolsets` value that would serve it. `koru.bat mcp-add`
registers every toolset; the table of sizes and the rules are under *Toolsets*
in [MCP.md](../../crates/koru-mcp-server/MCP.md#toolsets).

On Windows desktop, `koru-mcp.exe` is a thin stdio relay to Koru Agent's
supervised MCP worker (`koru-agent.exe --worker mcp`), which owns session
isolation, gateway reconnection, image uploads, and private Bot-service calls.
Run `koru-mcp.exe doctor` (with `--root <path>` for an isolated root) to check
worker, gateway, and Bots service reachability.

## Configure Claude

Open `%APPDATA%\Claude\claude_desktop_config.json` and merge this entry into
the existing JSON. Replace `<repo>` with the absolute repository path.

```json
{
  "mcpServers": {
    "koru": {
      "command": "<repo>\\target\\debug\\koru-mcp.exe",
      "args": [
        "serve",
        "--stdio",
        "--root",
        "<repo>\\.dev-data\\history-smoke"
      ]
    }
  }
}
```

JSON does not allow trailing commas or comments. Validate the file before
restarting Claude:

```powershell
Get-Content "$env:APPDATA\Claude\claude_desktop_config.json" -Raw | ConvertFrom-Json
```

Fully quit Claude, including its notification-area process, then reopen it.
Koru should appear under the tools/connectors menu. Claude starts and stops the
bridge; do not separately run `koru.bat mcp --console` for this connection.

## Discover the Koru model

Before asking Claude to edit, ask:

> Use Koru's `get_documentation` tool with
> `{"uri":"koru://docs/essentials"}`. Summarise the node model and the supported
> `edit_document` operations before making any changes.

`koru://docs/essentials` is the short form, and what the tool answers with no
arguments. `koru://docs/model` is the contract's table of contents, never the
whole contract; the same tool answers one section at a time
(`{"section":"tasks"}`), as does the resource `koru://docs/model/tasks`. Both are exposed as
standard MCP resources. Some bridges, including versions of remote-device
proxies, do not forward `resources/list` or `resources/read`;
`get_documentation` returns the same text as a normal tool call and is the
portable fallback. An empty resource list from a
proxy does not mean Koru failed to publish the resource. The `edit_document` input
schema itself is fully inlined, so Claude should not receive unresolved
`$ref`/`$defs` pointers.

## Smoke test

Ask Claude:

> Use Koru's `get_documentation` tool for `koru://docs/essentials`. Then create a
> document called "Claude bulk-create smoke" in one `create_document` call. Use
> a UUID idempotency key and `initial_operations` containing three ordered
> paragraphs and one task. Read it back, verify the create result equals the
> read projection, and tell me whether the `create_document` and
> `edit_document` schemas contain unresolved `$ref` values.

This checks documentation discovery, the host's refreshed tool schema,
content-first creation, ordering, returned node ids, and semantic read-back. A
second call with the same key and identical input must return the original
success without adding another document; changing the input while retaining the
key must return `idempotency_conflict`.

For the cross-document path, ask Claude:

> Use Koru. List my workspaces and documents. Read the History smoke document,
> then extract its first paragraph into a new document called "Claude extracted
> paragraph" and leave a /document reference where the paragraph was. Read both
> documents again and report their new revisions.

Claude sends semantic MCP calls. It does not create Loro operations, nested
document nodes, anchors, marks, or attributes itself.

## Troubleshooting

- `store_unreachable` means no Koru Store is listening for that exact `--root`.
  Start it; the bridge dials again on the next call and needs no restart of its
  own. `storage_failed` is the other answer — Store is running and its storage
  failed.
- A JSON parse position from Claude means the desktop config is invalid; run
  the PowerShell validation command.
- If tools use old schemas or accept `ordinal`, fully quit Claude so its old
  child process exits, rebuild `koru-mcp`, and reopen Claude.
- If `koru://docs/model` does not appear in Claude's resource browser, call
  `get_documentation` directly. If that tool is also absent, Claude or its
  proxy is still connected to an older `koru-mcp.exe`.
- A revision conflict is safe: ask Claude to read the document again and retry.
- Use an isolated root while testing because MCP write tools modify documents.
- MCP connection, resource, and tool-call diagnostics are written to
  `<store-root>\logs\koru-mcp.log.YYYY-MM-DD`. Each startup line includes the
  executable path, process id, and version, which makes an old proxy-launched
  binary visible. Logs roll daily and retain seven files.

Anthropic's current local-server guidance recommends packaged MCPB extensions
for distribution. The raw config above is appropriate for this development
binary; a future Koru release can package the same stdio command as MCPB.

References: [Anthropic local MCP servers](https://support.claude.com/en/articles/10949351-getting-started-with-local-mcp-servers-on-claude-desktop), [Anthropic custom connectors](https://support.claude.com/en/articles/11175166-get-started-with-custom-connectors-using-remote-mcp)
