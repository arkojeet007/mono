# MCP semantics

| | |
| --- | --- |
| How document semantics cross the MCP boundary | this file |
| Connect Claude Desktop, ChatGPT/Codex, or a local Ollama model | [guide/user/](../../guide/user/README.md) |
| What the surface does not do yet | [docs/mcp/BACKLOG.md](../../docs/mcp/BACKLOG.md) |
| The bridge's own executable, and how it is found | [docs/contributing/operations/RUNBOOK.md](../../docs/contributing/operations/RUNBOOK.md) |

This is the canonical contract for exposing Koru through Model Context
Protocol. Read it before adding a tool, operation, result field, or internal
object to `koru-mcp`.

**This file ships in every release at `docs/mcp/README.md`, beside the
executables.** That installed path is the contract: the server looks for
exactly that relative path, so it never changes.
`koru_update::RELEASE_DOCUMENTS` (`crates/koru-update/src/exe.rs`) names it.
The source is this file, `crates/koru-mcp-server/MCP.md`, kept beside the
server so the repository builds without the `docs/` checkout; the release
packager copies it to the installed path (`RELEASE_DOCUMENT_SOURCES` in
`crates/koru-release/src/package.rs`), and
`every_runtime_document_is_explicit_and_present` fails if they disagree.

The running server serves this file **one section at a time, never whole**:
it is past 80 KB, and an agent that was handed it in one answer could not
read it back (Claude Code stops a read at 25k tokens). Its
[Essentials](#essentials) section alone is the standard MCP resource
`koru://docs/essentials` — the short form an agent reads before its first
mutation, served from this file so it cannot drift from the long one.
`koru://docs/model` is the **table of contents**: each `##` section's slug,
title, one-line summary (the section's first sentence) and approximate size
in tokens, with the slugs of its `###` children. `koru://docs/model/<slug>`
is one section, with its `###` children; a `###` slug answers that
subsection alone. Clients without MCP resource support retrieve the same
text with `get_documentation`: no arguments answer the essentials,
`{"uri":"koru://docs/model"}` the contents, and `{"section":"creating-a-complete-document"}`
(or the same with `"uri":"koru://docs/model"`) one section, named by its
heading's slug; an unknown section lists the sections it could have named.
The tool answers the markdown itself as its text block and `{uri,
mime_type, section?, text}` as structured content, plus `sections` — the
contents as `{slug, title, summary, tokens, subsections}` — for the table of
contents. Some desktop bridges and remote-device proxies forward
tools but omit `resources/list` and `resources/read`; an empty resource list
therefore does not mean this contract is absent. `get_documentation` is the
portable discovery path and must remain available even while the standard
resources exist.

## Essentials

The short form of this contract — enough to find, read, create and edit
correctly. It is served on its own as `koru://docs/essentials`, and is what
`get_documentation` answers with no arguments. Every heading named below is
a section of this file; `koru://docs/model` lists them all with a summary and
a size, and `get_documentation({"section":"<slug>"})` answers one: the slug
is the heading in lower case with spaces as `-`, so *Creating a complete
document* is `creating-a-complete-document`. The whole file is never one
answer.

**Finding things.** `list_workspaces` first; every other call names a
`workspace_id`. `list_documents` is a workspace's document tree (`id`,
`parent`, `title`, `kind`) and, in `folders`, the Koru folders its documents
sit in; `search_documents` finds **nodes** by words, tags
and attributes, in one workspace or in all of them; `list_tasks` lists what is
outstanding, and `update_task` completes, reopens, re-dates or re-prioritises
one by the ids its row carries, with no document read. Ids are UUIDs: a workspace id, a document id and a node id are
different things even when they look alike. You never invent one: a new
node's id is left out, or given a local name, and the server mints it.

**Reading.** `read_document` returns the whole document as `nodes` in
preorder — each with `node_id`, `parent_id`, `kind`, its `content` (`text`,
`attributes`, `runs`) — and an opaque `revision`. Row 0 is the title node,
whose id is `root_node_id`. That revision and those node ids are what every
edit is addressed with; numeric positions are never accepted.

**Creating.** One call makes a complete document:

```jsonc
{"workspace_id": "…", "title": "Dad jokes",
 "idempotency_key": "<a UUID>",            // optional: a retry replays, for seven days
 "initial_operations": [                   // root_node_id left out: the title node is "root"
   {"op": "insert", "node_id": "q", "parent_id": "root",
    "after_node_id": null, "kind": "paragraph", "text": "Why did the scarecrow win an award?"},
   {"op": "insert", "node_id": "a", "parent_id": "root",
    "after_node_id": "q", "kind": "paragraph", "text": "He was outstanding in his field."},
   {"op": "set_mark", "node_id": "a", "expected": "He was outstanding in his field.",
    "start_utf8": 7, "end_utf8": 18, "mark": "bold", "on": true}]}
```

`"q"` and `"a"` are **local names**: any string that is not a UUID names a
new node for the rest of the request, and the server mints its UUID. Leave
`node_id` out when nothing later names the node. The answer carries
`created`, each name (or the index of an operation whose id was left out)
mapped to its minted UUID: `{"root": "…", "q": "…", "a": "…"}`. A UUID you
send is used as given. [New node ids](#new-node-ids) has the rules.

Every `parent_id` is the root or an earlier insert; `after_node_id` is `null`
for first or an earlier sibling; a seed takes `insert`, `insert_inline`,
`set_done`, `set_language` and `set_mark` only — tags and attributes come
afterwards with `edit_document`. Without `initial_operations` the document is
a title and one empty paragraph. The result is the projection `read_document`
returns, so its node ids can be used at once. `parent_document_id` nests the
new document under another; `kind` is `page` or absent. Body kinds: `task`,
`paragraph`, `quote`, `listblock`, `table`, `code`, `divider`.
Never Markdown in `text`, and never a node of kind `document` in a body.

**Editing.** Read first, then send that read's `revision` as `base_revision`
and, on every operation that touches an existing node, its exact current
text as `expected`:

```jsonc
{"workspace_id": "…", "document_id": "…", "base_revision": "<from the read>",
 "operations": [
   {"op": "replace_text", "node_id": "…", "expected": "Buy milk", "text": "Buy oat milk"},
   {"op": "insert", "node_id": "plumber", "parent_id": "<root_node_id>",
    "after_node_id": "…", "kind": "task", "text": "Call the plumber"},
   {"op": "set_done", "node_id": "plumber", "expected": "Call the plumber", "done": true},
   {"op": "set_mark", "node_id": "…", "expected": "Buy oat milk",
    "start_utf8": 4, "end_utf8": 12, "mark": "italic", "on": true},
   {"op": "set_heading", "node_id": "…", "expected": "Thursday morning", "heading": 2},
   {"op": "set_highlight", "node_id": "…", "expected": "Buy oat milk",
    "start_utf8": 4, "end_utf8": 7, "highlight": "yellow"},
   {"op": "move", "node_id": "…", "expected": "…", "parent_id": "…", "after_node_id": null},
   {"op": "remove", "node_id": "…", "expected": "…"},
   {"op": "set_attribute", "node_id": "…", "expected": "Call the plumber",
    "key": "koru.due", "value": {"type": "date", "value": "2026-08-30"}},
   {"op": "set_attribute", "node_id": "…", "expected": "Call the plumber",
    "key": "koru.priority", "value": {"type": "text", "value": "high"}},
   {"op": "add_tag", "node_id": "…", "expected": "Call the plumber", "tag": "home/errands"}]}
```

The batch applies in order and atomically, or not at all. A new node's
`node_id` is a local name (`"plumber"`) or left out, as in a seed, and the
answer's `created` maps it to the minted UUID. `remove` takes the
whole subtree, and works on an image block: a block with no text has nothing
for `expected` to compare, so for an image `remove`, `move`, `set_align`,
`set_done`, `set_attribute` and `clear_attribute` ignore it (send an empty
string). Setting `koru.due` on an image or a file that is not already a task
is refused. `set_mark` formats a byte range — `bold`, `italic`,
`underline`, `strike` or `code`, on or off — and a read reports the result in
`runs`. `set_heading` sets `metadata.heading` to 1–6, or `null` for body text.
`set_highlight` sets `runs[].highlight` to `yellow`, `green`, `blue` or `pink`
over the same kind of byte range, or `null` to clear; any other name is
refused. `set_align` aligns a block's lines — `start` (the default),
`center` or `end` — on a paragraph, heading, quote or image, and a read
reports it in `metadata.align`. `insert_inline` puts a reference to another
document, to a file or to a web address into a node's text at a UTF-8 byte
offset `at_utf8`: `{"type": "document", "document_id": "…"}`,
`{"type": "attachment", "file_id": "…"}` or `{"type": "link", "url":
"https://…", "label": "caption"}` (`http`, `https` or `mailto`; the caption
defaults to the address).
`set_language` labels a `code` block. An image is not an operation.
`create_image_upload` returns a short-lived URL; PUT the raw bytes there
(PNG, JPEG, GIF or WebP, up to 8 MiB), then `add_image` or `replace_image`
with that `upload_id`. Do not send the bytes in a tool argument. Attribute values are the shapes a read
reports: `date` `{value: "YYYY-MM-DD"}`, `datetime_zoned` `{instant_ms,
timezone}`, `datetime_floating` `{wall}`, `text`, `number`, `bool`, `url`.
`koru.due` takes a `date` or a `datetime_zoned` and makes the node a task;
`koru.priority` is a `text` token, one of `low`, `medium`, `high`, `urgent`,
never a number; `koru.color` takes its own tokens. A tag is a name
(`parent/child`), never an id you invent.

**When it fails.** `stale_node` or `precondition_failed`: the document
changed under you; read again, find the block by its text, and retry with
the new revision. `idempotency_conflict`: that key was used for a different
request. `attribute_rejected` and `unknown_attribute` say which key and why.
An unknown field is an error, never an ignored no-op.

**Also here.** `extract_to_document` moves blocks into another document and
leaves a link behind; `save_document_version`, `list_document_versions`,
`compare_document_versions` and `restore_document_version` are history;
`list_files`, `search_files`, `get_file`, `read_file` and `ensure_file_note`
are files; `list_external_folders`, `list_external_folder`,
`search_external_files` and `read_external_file` read the folders on disk a
workspace holds, and `write_external_file`, `create_external_folder`,
`rename_external_entry` and `recycle_external_entry` change one its owner
opened to writing ([Folders on disk](#folders-on-disk)); `list_chats`,
`search_chats` and `read_chat` read Koru AI chats.
The sections below have every rule. Before relying on a feature, read its
section: [Creating a complete document](#creating-a-complete-document),
[Typed blocks, text, and ordering](#typed-blocks-text-and-ordering),
[Attributes and tags](#attributes-and-tags), [Tasks](#tasks),
[Searching](#searching), and
[Preconditions, history, and durability](#preconditions-history-and-durability).

## Native mini apps

`create_task_document_app`, `find_task_app_lists`, and
`update_task_document_app` use two provisional bounded catalogs:
`koru:task-document:0.1-proposal1` and `koru:composition:0.1-proposal1`.
The creation tool's historical name covers both catalogs. These are native Koru host tools, distinct
from the browser-based MCP Apps document view described under Views.
They use the existing desktop stdio bridge in registered managed Koru chats:
Codex, Claude, OpenCode, Kimi, Grok, Antigravity, Devin, GitHub Copilot, Qwen
Code and Muse. The service's managed
provider registry determines eligibility; an arbitrary `agent-` id does not.
The installed bridge and a supported managed runtime are required. Antigravity
uses `agy acp --stdio`, not a raw `agy` terminal session.
For Codex launches Koru disables the inherited `koru` server entry and supplies
the same bridge under the reserved, explicitly enabled `koru_desktop` alias.
This avoids merging an inherited HTTP `koru.url` with stdio command fields.
The overrides apply only to the launched process; the person's configuration
file and unrelated MCP entries are unchanged. Other providers keep `koru`.
The reserved alias must not itself be configured as an HTTP server: Codex's
deep merge would still make that configuration conflict with stdio.
The `mini-apps` toolset is on by default; an explicit `--toolsets` selection
must include it to publish these three tools.

Each call requires `capability`, the expiring permission supplied with the
current Koru message. An external MCP connection without that permission
cannot create a native tab. The worker binds it to one exact live attempt,
chat, stored profile, workspace grants and host lifetime. It expires on
completion, cancellation or loss of the live stream. An old permission does
not acquire a newer attempt's authority, even when the agent session is reused.
Never invent or repeat a permission in ordinary prose. The permission is
outside the 4096-byte A2UI envelope; no renderer, tab, profile or revision
authority comes from model arguments.

Creation takes `version: "1.0"` and one `createSurface`, with `surfaceId`,
`catalogId`, `sendDataModel: false` and `components`. Choose one catalog:

- `koru:task-document:0.1-proposal1` has exactly five fixed components:
  `TaskDocument`, `TaskListSelector`, `TaskCollection`, `DocumentSearch`, and
  `DocumentHost`. The schema fixes their IDs and graph. The root's `arrangement`
  is `tasks-first` or `document-first`.
- `koru:composition:0.1-proposal1` supports `Row`, `Column`, `Box`, `Text`,
  `Spacer`, `Divider`, `Button` and exactly one `DocumentHost`. The tree starts
  at `root`, has at most 32 components and depth 8, and fits in 4096 UTF-8 bytes.
  Use this catalog for document buttons above a shared editor. Rows/columns
  use `children` arrays of component IDs; a Box has one child. Literal labels
  belong in `text` on Text/Button. Buttons use the typed action below; there
  is no `Tabs`, `onClick`, `selected`, `style`, `styles` or `data` property.

Composition placement belongs in `layout`: `width`/`height` are `Hug` or `Fill`,
`gap`/`padding` use named spacing tokens (`S0`, `S0_5`, `S1`, `S1_5`, `S2`,
`S2_5`, `S3`, `S3_5`, `S4`, `S5`, `S6`, `S7`, `S8`, `S10`, `S12`), and
`align` is `Start`, `Center`, `End` or `Stretch`. Box decoration belongs in
`decoration`, using the published surface/radius tokens. Text has `role` and
`ink` tokens; a Spacer has `space`. The tool schema defines which optional
properties apply to each component. Omit unused fields.

Resolve the actual document IDs using `list_documents` in the current
workspace. Each reference is `{"workspace":"current","documentId":"UUID"}`,
including references inside button actions. Clicking a button selects its
document locally; the host highlights the current document's button. Document
bodies, task rows, raw CSS/pixels, arbitrary callbacks and `sendDataModel: true`
are refused.

Four-document composition example (replace all illustrative document UUIDs
with the discovered IDs, and add the current message's `capability` beside
`version` and `createSurface` when calling the MCP tool; do not add an argument
wrapper):

```json
{
  "version": "1.0",
  "createSurface": {
    "surfaceId": "four-documents",
    "catalogId": "koru:composition:0.1-proposal1",
    "sendDataModel": false,
    "components": [
      {"id":"root","component":"Column","children":["buttons","document"],"layout":{"width":"Fill","height":"Fill","gap":"S4","padding":"S4"}},
      {"id":"buttons","component":"Row","children":["travel","next","restaurants","notes"],"layout":{"width":"Fill","gap":"S2"}},
      {"id":"travel","component":"Button","text":"Travel","action":{"type":"SelectDocument","target":"document","document":{"workspace":"current","documentId":"11111111-1111-4111-8111-111111111111"}}},
      {"id":"next","component":"Button","text":"What to do Next","action":{"type":"SelectDocument","target":"document","document":{"workspace":"current","documentId":"22222222-2222-4222-8222-222222222222"}}},
      {"id":"restaurants","component":"Button","text":"Best Restaurants","action":{"type":"SelectDocument","target":"document","document":{"workspace":"current","documentId":"33333333-3333-4333-8333-333333333333"}}},
      {"id":"notes","component":"Button","text":"Trip Notes","action":{"type":"SelectDocument","target":"document","document":{"workspace":"current","documentId":"44444444-4444-4444-8444-444444444444"}}},
      {"id":"document","component":"DocumentHost","document":{"workspace":"current","documentId":"11111111-1111-4111-8111-111111111111"},"layout":{"width":"Fill","height":"Fill"}}
    ]
  }
}
```

`find_task_app_lists` resolves named and empty lists explicitly. It takes
`query` (at most 128 characters), `offset` (0 through 1,000,000), and `limit`
(1 through 20, default 20). It returns a bounded `lists` page of `listId` and
`name`, plus `next_offset`. Existing `list_documents` resolves document IDs
using the exact workspace identity supplied for the current message.

Refinement takes one `updateComponents`. For the task/document catalog, replace
only the root's named arrangement. For composition, provide the complete tree
from the current declaration, preserving component IDs, kinds (Row/Column may
interchange), document references and actions; change supported layout, labels
and tokens only. Its `surfaceId` must match the current message's explicit target.
The host retains the original controls/editor and rejects a changed tab,
scope, lifetime or revision. Do not put a speculative `baseRevision` field
inside the upstream A2UI envelope.

Successful creation/refinement returns `status: "offered"` and
`application_acknowledged: false`. The full validated declaration travels
only through the existing typed live AI stream. This receipt is not evidence
that a tab opened or changed. History never replays a native command. If no
app opened after interruption, use Retry when available or send a fresh
request. Ordinary task, search and editor interactions stay local.

Koru does not persist these permissions in its chat request/history formats
or ordinary logs. It redacts echoed permission spellings before managed
events leave the adapter, including split text deltas, and suppresses raw
mini-app tool activity bodies. The agent's own transcript and bounded
in-memory session replay may retain an expired permission; expiry still
prevents reuse. Install `koru-mcp` beside the Agent: an absent bridge leaves
ordinary chat available and reports mini-app tools unavailable.

## Keeping this contract current

The provisional native mini-app tools are described under
[Native mini apps](#native-mini-apps). Their catalog names remain a feature
proposal pending maintainer acceptance.

This file is part of Koru's public MCP interface, not an implementation note.
Every change to an MCP tool, request or result schema, error/retry rule, or
document semantic must update this file in the same change. Development servers
read the repository copy directly. The release packager names this file
explicitly, refuses to package without it, and copies it only after building
`koru-mcp`, so every release serves the latest checked-out contract rather than
a string embedded in the executable.

The current full catalog contains 28 tools: 25 ordinary tools and three view tools for MCP Apps hosts.
The tool surface is:

- `get_documentation`, `list_workspaces`, `list_documents`, `search_documents`,
  `list_tasks`, `read_document`, `list_files`, `search_files`, `get_file`, and
  `read_file` for discovery and reads;
- `create_document`, `edit_document`, `update_task`, `create_image_upload`,
  `add_image`, `replace_image`,
  `ensure_file_note`, and `extract_to_document` for durable semantic
  mutations; and
- `save_document_version`, `list_document_versions`,
  `compare_document_versions`, and `restore_document_version` for history; and
- `list_chats`, `search_chats`, and `read_chat` for bounded, read-only access to
  Koru AI chats; and
- `list_external_folders`, `list_external_folder`, `search_external_files`,
  and `read_external_file` for read-only access to the folders on disk a
  workspace holds; and
- `write_external_file`, `create_external_folder`, `rename_external_entry`,
  and `recycle_external_entry` for changes in a folder on disk whose owner
  set its MCP access to *Read and write*; and
- `create_task_document_app`, `find_task_app_lists`, and
  `update_task_document_app` for a live native Koru chat host, under its
  expiring per-message permission; and
- `show_document`, which shows a person a document in an interactive view,
  for hosts that render MCP Apps, with `read_image` and `watch_document`,
  which that view draws a document's images from and hears of a change
  through ([Views](#views)).

A bridge serves every one of them unless it was started with `--toolsets`,
which narrows it to named groups — see [Toolsets](#toolsets).

A **delegated run** reaches a different server — six artifact tools at
`/v1/runs/<RunId>/mcp`, never the bridge above — described under
[The run endpoint](#the-run-endpoint).

## What `tools/list` publishes

The `tools/list` reply is one JSON line that every connected agent reads into
its context, so it carries what an agent needs to choose and call a tool and
nothing else ([ADR-433-compacttools](../../docs/decisions/ADR-433-compacttools.md)).
This file is the long form; the reply points here.

- **Each tool:** its name, a title, one description, an input schema and
  safety hints. **Every tool publishes `readOnlyHint`, `destructiveHint` and
  `openWorldHint` as booleans**, the view and mini-app tools included,
  because OpenAI's app directory refuses a submission in which any tool
  lacks one (`annotations_required`). A read-only tool's `destructiveHint` is
  `false`, and it publishes no `idempotentHint`, which MCP defines as
  meaningful only when `readOnlyHint` is false. `openWorldHint` is `false`
  everywhere: every tool reaches only the person's own Koru data.
- **Destructive means it can overwrite, remove or restore over content**,
  even though the document's history keeps what was replaced:
  `edit_document`, `extract_to_document`, `replace_image`,
  `restore_document_version` and `update_task`. Creating a document, an
  image, a file's note, an upload or a saved version only adds, and a hosted
  claim changes no content, so those are `destructiveHint: false`.
- **No `outputSchema`.** Every result is still a JSON object in
  `structuredContent` beside a text copy; its shape is the table under
  [Results](#results) below. A field marked `?` may be `null` or absent.
- **Prose lives in the description, not in the schema.** A workspace tool's input schema is
  generated from the Rust request types and then compacted by
  `crates/koru-mcp-server/src/published_schema.rs`: every `description`,
  `title` and `$schema` is dropped, a local `$ref` is replaced by its
  definition and `$defs` removed, and an integer width (`int64`, `uint`) is not
  published as a `format`. A doc comment on a request field is therefore a note
  for developers; what an agent needs from it is written in the tool's
  description.
- **A tagged union is one closed object.** `edit_document`'s `operations`,
  `create_document`'s `initial_operations`, `inline` and an attribute `value`
  each publish one object whose tag (`op` or `type`) is an `enum`, whose
  properties are the union of the variants', with `additionalProperties:
  false`, and whose description is generated from the variants — for example
  `insert(parent_id, kind, text, node_id?, after_node_id?)`. Which fields a
  given op takes is enforced by the server, which rejects an unknown or
  misplaced field with an error rather than ignoring it.
- **The native mini-app catalog keeps its normative branches.** Its hand-authored
  input schemas retain every per-component `oneOf`, exact `id`/`component` pair,
  required field and task bucket/list exclusion. Only top-level `$schema` and
  `title` annotations are removed. Generic tagged-union flattening loses these
  relationships and is not used for that catalog. **They are the one place a
  local `$ref` is published**, with its `$defs`: inlined, the create schema
  grows by about 3 KB and `create_task_document_app` no longer fits one page
  of the [paged list](#pages-off-by-default) (7,970 bytes against 7,000, measured
  2026-11-20). The compactness test exempts these three tools from the
  `$ref` rule and no other.
- **One type per branch.** Unions such as string-or-null are published as
  `anyOf: [{"type":"string"}, {"type":"null"}]` rather than a `type` array.
  This improves portability to clients that only accept a single type name.
  Explicit null remains distinct from omission; required fields, numeric
  bounds, enums and object constraints retain their meaning. The same rule
  applies recursively to local and hosted tool catalogs.
- **Kept:** every property name, type, enum value and `required`, `minimum` and
  `maximum`, a string `format` (`uuid`), and a default that names a value
  (`"open"`, `"relevance"`). `compaction_keeps_every_parameter_name_and_value`
  compares the published schemas with the generated ones.

The reply was 57,071 bytes before this and 17,137 bytes after it; `set_mark`
in both operation unions took it to 17,973, `add_image`, a 22nd tool, to
19,005, `set_heading` with `set_highlight` to 19,428, and `set_callout_look`
to 20,375, under one budget last set at 20,500 bytes
([ADR-471](../../docs/decisions/ADR-471-mcpessentials.md),
[ADR-473](../../docs/decisions/ADR-473-addimage.md)). It was 20,491 bytes
when that budget was split into one per [toolset](#toolsets), and
`update_task`, a 23rd tool, took it to 21,908. Trimming `edit_document`'s
and `create_document`'s descriptions to what forms a valid call — the rest
is in the sections they name — brought it back to 21,451. It cannot get
under 8 KiB with 21 typed tools: the names, titles, safety hints and typed
parameters alone come to about 9.6 KB before a word of description. That
matters for Grok CLI 1.0.34, which can lose an 8,192-byte chunk of any longer
line it reads from a stdio server — see the ADR for what was measured.

### Toolsets

Every agent reads the whole reply into its context when a session starts,
whether it then touches one document or none. So the
tools are grouped into **toolsets**, and a bridge started with
`--toolsets docs,tasks` lists only those and `core`
(`crates/koru-mcp-server/src/toolsets.rs`). **Without the flag every toolset
is on**; the flag only narrows. It is one server either way, not one per
group (maintainers, 2026-11-02).

| Toolset | Tools | Bytes | ~Tokens | Budget |
| --- | --- | ---: | ---: | ---: |
| `core` — always on | `get_documentation`, `list_workspaces` | 783 | 196 | 860 |
| `docs` | `list_documents`, `search_documents`, `read_document`, `create_document`, `edit_document`, `create_image_upload`, `add_image`, `replace_image`, `extract_to_document` | 14,106 | 3,527 | 15,010 |
| `files` | `list_files`, `search_files`, `get_file`, `read_file`, `ensure_file_note` | 2,419 | 605 | 2,500 |
| `versions` | `save_document_version`, `list_document_versions`, `compare_document_versions`, `restore_document_version` | 2,122 | 531 | 2,250 |
| `tasks` | `list_tasks`, `list_task_lists`, `create_task`, `update_task`, `delete_task`, `create_task_list`, `update_task_list` | 7,810 | 1,953 | 8,600 |
| `chat` | `list_chats`, `search_chats`, `read_chat` | 1,555 | 389 | 1,710 |
| `mini-apps` | `create_task_document_app`, `find_task_app_lists`, `update_task_document_app` | 11,810 | 2,953 | 12,900 |
| `folders` | `list_external_folders`, `list_external_folder`, `search_external_files`, `read_external_file`, `write_external_file`, `create_external_folder`, `rename_external_entry`, `recycle_external_entry` | 4,812 | 1,203 | 5,250 |
| `routines` | `list_routines` (external Person — read-only) | 512 | 128 | 560 |
| `memory` | `read_bot_memory`, `list_seen` (external Person — read-only) | 999 | 250 | 1,095 |
| `bots` | `list_bots`, `create_bot`, `message_bot`, `list_conversations`, `read_conversation` | 3,227 | 807 | 3,520 |
| the view tools — listed with `docs`, in no toolset | `show_document`, `read_image`, `watch_document` | 1,583 | 396 | 1,650 |
| every external toolset on (52 tools) | the whole `tools/list` reply, envelope included | 51,783 | 12,946 | 56,005 |
| native Bot default catalog (51 tools, including Room handoffs) | `core` (548), `docs` (6,560), `files` (1,377), `tasks` (6,899), `chat` (1,219), `folders` (3,770), `routines` (6,991), `memory` (1,860), `bots` (4,567) | 33,791 | 8,448 | 37,000 |
| native global Bot catalog (61 tools) | `core` (548), `docs` (10,862), `files` (1,877), `tasks` (6,899), `chat` (1,219), `folders` (3,770), `routines` (6,924), `memory` (1,890), `bots` (5,210), `versions` (1,893) | 41,092 | 10,273 | 43,000 |

A toolset's bytes are its tools as published, one separator each; the reply
adds about 45 bytes of envelope. Tokens are bytes over four. Measured
2026-12-03 after enabling the supervised M3 external Person Bot surface
(`routines`, `memory`, `bots`) and Bot self `read_bot_memory` in the shared
registry; existing external group budgets are retained, new group ceilings are
set at measured +10% (held by `each_toolset_is_within_its_budget` and
`the_published_tool_list_is_compact_and_within_its_budget`), and the native Bot
catalogs are measured separately by `bot_default_catalog_is_within_its_budget`
and `bot_global_catalog_is_measured_separately`. Raising
one is a decision recorded here. Both native rows were measured on
2026-12-17 with the actual required operation ids, two in the default
catalog and four in the global one. Both remain within the existing limit.

**`folders` was raised from 2,410 to 5,250 on 2026-12-22**, and the whole
list with it from 53,165 to 56,005. The toolset went from four tools that
read to eight: the user decided that an agent may also write in a folder its
owner opens to it ([Folders on disk](#folders-on-disk)), and writing means
the four things Koru's own folder menu does. The four new tools measure
2,582 bytes together; the ceiling is the 4,770 measured then plus about 10%.

**Both native Bot catalogs were raised the same day**, the default from
32,000 to 37,000 and the global from 38,000 to 43,000. The user decided that
a Bot reaches a workspace's folders on disk under the same per-folder
setting as an agent connected through MCP, so the eight `folders` tools
joined both catalogs: 3,770 bytes as a Bot is sent them, about 940 tokens on
every Bot turn. The default catalog measures 33,791 bytes and the global one
41,092. Listing these tools only to a Bot whose workspace holds a folder
would take the cost off every other Bot; the catalog is the same for every
Bot of a kind today, so that is not built.

The legacy external Bot task tools and their `bots.read`, `bots.run` and
`bots.configure` scopes remain retired (since 2026-11-20). The unified registry
serves both surfaces from one specification:
- **Native Bots** receive 51 tools (`core`, `docs`, `files`, `tasks`, `chat`,
  `folders`, `routines`, `memory`, `bots`) over the private `bots_workspace`
  IPC boundary. A global Bot receives 61, including all four `versions` tools. The current
  task limits what it can run. Mini-apps and `extract_to_document` remain
  unavailable to both.
- **External MCP** runs inside the supervised `koru-agent --worker mcp` process
  (with `koru-mcp` acting as a thin stdio relay) and routes the 8 external
  Person Bot tools (`list_bots`, `create_bot`, `read_bot_memory`,
  `list_routines`, `list_seen`, `message_bot`, `list_conversations`,
  `read_conversation`) over the private `MCP_BOTS` IPC service authenticated by
  the Agent's `McpBotsServiceAuthority` — never widening `bots.manage` to
  ordinary bearer tokens. Routine mutations, seen writes, and destructive Bot
  lifecycle controls remain outside the external MCP surface.

**The folders toolset was added on 2026-12-03** with a budget of its
measured 2,188 bytes plus about 10%, and the total raised with it by that
budget, to 42,800.

**The `core` and `chat` budgets were raised on 2026-12-03**, from 770 to
860 and from 1,510 to 1,710 bytes, and the total with them from 40,100 to
40,390. Every read-only tool began publishing `destructiveHint: false`, 24
bytes a tool, because OpenAI's app directory refuses a tool without it
(above); both toolsets are all reads and had less headroom than that. Each
is its measured size plus about 10%. The other toolsets absorbed the same
bytes within their budgets, and the view tools within theirs.

**The mini-apps budget was raised on 2026-11-20**, from 5,550 to 12,900
bytes, and the total with it from 32,750 to 40,100. The toolset had grown to
11,738 bytes when document mini apps joined task ones (`078001b6b`,
`3f4f45e79`): the creation and update schemas carry the composed document's
components as hand-written `oneOf` branches, which must stay whole. Raised
to its measured size plus about 10% when the branch was merged into main,
rather than cut down without the A2UI work's review. Since the toolset is on
by default, every session pays about 2,900 tokens for it; turning it off by
default, or shortening those schemas, is the way back down.

**The view tools have a budget line of their own** (2026-11-11), and the
total grew by it, from 25,550 to 27,200. They are in no router, so in no
toolset's budget; the first two were paid for out of the toolsets' headroom
and had used all but 42 bytes of it, which made the next tool in *any*
toolset a refusal about tools it did not add. The line is measured the way
a toolset's is, and held by `the_view_tool_names_its_view_and_the_tool_it_runs_as`.
Every row of the table was measured again on 2026-12-03.

- **Every tool is in exactly one toolset**, and `core` is in every bridge:
  nothing else can be called without the documentation and a workspace id.
- **A tool whose toolset is off is not listed, and a call to it is refused**
  with a tool result marked `isError: true` — not a JSON-RPC error, because
  an agent acts on a tool result as the answer to its call, where a protocol
  error is more often shown as a failure of the bridge. The result is the
  ordinary failure shape, `{code: "toolset_disabled", message, details}`: the
  message names the tool, its toolset, the toolsets that are on and the
  `--toolsets` value that would serve it, and `details` carries `tool`,
  `toolset`, `enabled_toolsets` and that value as `toolsets_flag`. A name that
  is no tool at all is still the router's own "tool not found" error.
- **The bridge says which toolsets are on** when some are off: the server
  instructions and the table of contents (`koru://docs/model`, and
  `get_documentation` with that uri) end with one sentence naming them. A
  section about a tool that is off is still served; the sentence says those
  tools are not. With every toolset on, neither changes.
- **The toolsets do not depend on each other.** `tasks` alone lists a task
  and changes it — `update_task` completes, reopens, re-dates and
  re-prioritises by the ids a row carries, with no document read
  ([Changing a task](#changing-a-task)). The one gap a narrower bridge opens
  deliberately is a file's note, which is read and edited through `docs`.
- `--toolsets` takes comma-separated names, spaces around them allowed;
  `core` may be named and changes nothing. An unknown or empty name stops the
  bridge with the list of names, rather than starting it without the tools
  someone asked for.
- **Koru AI's own providers** read `workspace_tool_catalog` and always see
  every tool, as they do with paging. A chat's bridge, which the session host
  starts for the chat's agent, is started without `--toolsets` today.

### Pages, off by default

The bridge can serve `tools/list` in pages, each response line under 7,000
bytes, as MCP pagination defines it: the reply carries `nextCursor` until the
last page, and the client sends it back as `cursor`. **It is off**, and a
bridge answers the whole list in one reply, because two agents a chat can
start read only the first page — Kimi 2.0.0 and Codex 0.156.1 register four
tools and never send the cursor back (measured 2026-09-26; see the ADR).
`koru-mcp serve --stdio --tool-pages on` turns it on for one bridge, `off`
forces one reply; without the flag the build's default applies
(`PAGED_TOOLS_BY_DEFAULT` in `crates/koru-mcp-server`). A chat's bridge is
paged for Claude, Grok and OpenCode, the agents measured to follow the cursor:
the session host passes the flag for those three (maintainers, 2026-09-26).

When on (`crates/koru-mcp-server/src/tool_pages.rs`):

- Pages are packed greedily from the router's sorted list, so the same build
  always pages the same way. Every tool is on exactly one page; a tool larger
  than a page on its own gets a page of its own.
- A cursor is opaque to the client and stable across calls and across bridges
  of the same build. A cursor the bridge did not hand out — and any cursor when
  paging is off — is a JSON-RPC `invalid_params` error (-32602), never a
  silent page one.
- Koru AI's own providers read `workspace_tool_catalog`, not `tools/list`, and
  always see every tool.
- The bridge logs every `tools/list` it answers — the cursor it was given, the
  tools it returned, the cursor it handed back — in `koru-mcp.log`, which is
  how an agent's paging was verified.

### Results

Internal bounded consumers reuse `project_node_content` for the same typed
text/attribute/run, blob-metadata and embed-target JSON that ordinary node reads
emit. This helper performs no target fetch and changes no tool or result shape.
An internal strict reader may refuse unsupported detail; ordinary MCP readers
retain their existing compatibility behavior.

What each tool answers, as the output schemas published until ADR-433 said
and as a test held them against real values. A failure is
`{ "code", "message", "details"? }` under `isError`.

| Tool | Result |
| --- | --- |
| `get_documentation` | `{ uri, mime_type, section?, text }`, plus `sections: [{ slug, title, summary, tokens, subsections }]` for `koru://docs/model`'s table of contents; the text block is the markdown itself |
| `list_workspaces` | `{ workspaces: [{ id, owner, name, created_at, last_opened_at?, icon?, color?, pinned, archived, deleted_at?, position }] }` |
| `list_documents` | `{ documents: [{ id, parent?, ordinal, title, kind, trashed_at?, trashed_by? }], folders: [{ id, parent?, ordinal, title, kind, trashed_at?, trashed_by? }] }` |
| `search_documents` | `{ hits: [{ workspace, workspace_name, document, node?, document_kind, mime?, kind, field, title, breadcrumb, breadcrumb_spans, snippet, spans, lifecycle, trashed_at?, trashed_by?, score, observed_modified_at_ms?, workspace_last_used_at_ms? }], next_offset?, updating_workspaces, corrected_query? }`; a span is `{ start, end }` |
| `list_tasks` | `{ tasks: [{ task, workspace_id, document_id, node_id, node_kind, title, breadcrumb, lifecycle, due?, priority?, list?, document_trashed, in_trash }], updating_workspaces, next_after?, restarted }` |
| `list_task_lists` | `{ workspace_id, lists: [{ list_id, name, color?, parent_list_id?, order? }] }` |
| `create_task_list` | `{ workspace_id, created, list: { list_id, name, color?, parent_list_id?, order? } }` |
| `update_task_list` | `{ workspace_id, list: { list_id, name, color?, parent_list_id?, order? } }` |
| `create_task` | the edit's `{ revision, history }` plus `task: { workspace_id, document_id, node_id, title, lifecycle, due?, priority?, list?, color?, today, tags }` |
| `list_files`, `search_files` | `{ files: [file] }`, a file being `{ file_id, name, mime, size?, hash, root_node_id, note_id?, parent? }` |
| `get_file` | a file |
| `read_file` | `{ file, offset, length, total_bytes, eof, base64 }` |
| `list_external_folders` | `{ folders: [{ folder_id, name, path, access }] }`, `access` being `read` or `read_write` |
| `list_external_folder` | `{ entries: [{ name, path, kind, bytes }] }`, `kind` being `folder`, `file` or `link` |
| `search_external_files` | `{ hits: [{ folder_id, path, name, kind, folder, snippet }] }` |
| `read_external_file` | `{ folder_id, path, offset, length, total_bytes, eof, fingerprint }` plus `text` when those bytes are UTF-8, else `base64` |
| `write_external_file` | `{ folder_id, path, created, bytes, fingerprint }` |
| `create_external_folder` | `{ folder_id, path, kind }` |
| `rename_external_entry` | `{ folder_id, from, path, kind }`, `path` being where the item is now |
| `recycle_external_entry` | `{ folder_id, path, kind, moved_to }`, `moved_to` being `recycle_bin` |
| `read_document`, `create_document` | `{ document_id, root_node_id, revision, schema_version, nodes }` — `nodes` in preorder, each with identity, parent, ordinal, depth, kind, typed metadata and typed content; a `code` node whose language is `mermaid` also carries `diagram` ([Diagrams](#diagrams)). `create_document` adds `created?` ([New node ids](#new-node-ids)) |
| `add_image` | the edit's `{ revision, history }` plus `{ node_id, created?, hash, mime, width, height, size }` |
| `ensure_file_note` | `{ note_id, created }` |
| `edit_document`, `restore_document_version` | `{ revision, history: entry }`, and `created?` from `edit_document`, an entry being `{ id, document, version, reason, recorded_at, label?, message?, boundary?, pinned }` |
| `update_task` | the edit's `{ revision, history }` plus `task: { workspace_id, document_id, node_id, title, lifecycle, due?, priority?, list?, color?, today, tags }`, read from the document after the edit ([Changing a task](#changing-a-task)) |
| `delete_task` | the edit's `{ revision, history }` plus `{ deleted: true, workspace_id, document_id, node_id }` |
| `extract_to_document` | `{ document_id, document_revision, source_revision, source_link_node_id, history: { document: entry, source: entry } }` |
| `save_document_version` | an entry |
| `list_document_versions` | `{ entries: [entry], next_before_at?, next_before_id? }` |
| `compare_document_versions` | `{ unchanged_nodes, changes }` — `unchanged_nodes` is a count |
| `list_chats` | `{ chats: [{ chat_id, title, message_count, created_at, updated_at }], next_cursor? }` |
| `search_chats` | `{ hits: [{ chat_id, message_id, chat_title, snippet, score }], next_cursor? }` |
| `read_chat` | `{ chat_id, title, total_messages, messages: [{ message_id, ordinal, role, state, markdown, truncated, created_at }], next_cursor? }` |
| `show_document` | `read_document`'s result plus `workspace_id`; the text block is one sentence naming the document, not its content ([Views](#views)) |
| `read_image` | `{ node_id, mime, width, height }`, and the image itself as an MCP image content block; for the view only ([Views](#views)) |
| `watch_document` | `{ changed, revision }`, when the document has left the revision asked about or after 25 seconds; for the view only ([Views](#views)) |

## The boundary

MCP exposes **Koru semantics**, never CRDT mechanics. A client asks to insert a
paragraph, create a document reference, extract a block, compare versions, or
restore one. The server translates that intent through `WorkspaceDoc` and
publishes the resulting Loro operations through the normal durable Store path.

**A chat's local agent reaches this bridge without any hand configuration**
(AGENTUX, [ADR-430](../../docs/decisions/ADR-430-chatagentbridge.md)): the session
host attaches `koru-mcp serve --stdio` to every session a chat creates, so
Codex, Claude, OpenCode, Kimi, Grok and Antigravity in a chat call the same tools a
hand-configured ChatGPT does, under the same local principal and policies.

Raw Loro updates, op ids, `TreeID`s, container keys, anchor characters, mark
keys, snapshot bytes, and version-vector arithmetic are not MCP input. Standard
Loro Protocol remains the peer-sync protocol; duplicating it in MCP would create
a second, incompatible CRDT protocol.

Every tool uses the official MCP SDK. `structuredContent` is always a JSON
object, request structs reject unknown fields, and stdio stdout contains MCP
framing only.

## Authorization and workspace scope

The semantic executor authorizes every call before it asks Store for data. A
request context carries the authenticated tenant and principal, Koru scopes,
and one of two explicit workspace authorities:

- the trusted local desktop MCP bridge uses all workspaces available to its
  local principal; and
- product callers such as Koru AI provide an explicit selected-workspace set.
  An empty selected set means no workspace access, never all workspaces.

Discovery and read tools require `read_documents`; document and history
mutations require `edit_documents`. `get_documentation` remains available
without a content scope so a caller can learn the contract before requesting
authority. `list_workspaces` filters its result to the authorized set. Every
tool carrying one `workspace_id` rejects an unselected workspace with
`permission_denied` before opening it. A cross-workspace search intersects its
requested IDs with the authorized set; an empty intersection is a successful
empty result and never falls through to Store search's ordinary empty-scope
meaning of every workspace.

Authorization is part of the shared executor rather than the MCP transport.
Koru AI calls that executor directly through the gateway's bounded internal
Store boundary, so it receives the same schemas, checks, semantic operations,
and results without an HTTP or MCP loopback.

Koru AI's durable tool activity is not a replay log. It retains the tool name,
status, timing, byte count, stable target workspace/document ids, and at most a
bounded public-safe failure summary. Raw arguments, results, queries, titles,
paths, and workspace content remain absent. The trusted desktop resolves a
target document's current title from Store for display, so a rename cannot make
AI audit data stale.

The semantic backend has two Store adapters, not two implementations. The MCP
desktop bridge uses its reconnecting local Store client. The product gateway
injects a typed embedded adapter over the already-running bounded Store worker.
That embedded port names Store operations such as workspace/document listing,
indexed search, snapshots, history, blobs, seeded creation, and durable update
publication; it carries no HTTP request, bearer, MCP envelope, discovery
address, or provider type. Both adapters end in the same `WorkspaceDoc`
operation code and the same structured tool result.

**The desktop bridge is never handed to a delegated run.** A run gets a
grant set resolved for it at its own endpoint ([below](#the-run-endpoint)),
which is a different thing from inheriting a bridge that already holds
every local workspace.

Chat tools are a separate authorization domain. The trusted local desktop MCP
bridge receives chat authority and reaches the AI service through the AI facet
of its existing Koru API client; it does not open `ai.db` itself. Product
contexts created with an explicit workspace selection receive no MCP chat
authority. The three public gateway operations require the existing `ai.chat`
scope, which is already included in the default desktop session. If the gateway
or AI worker is unavailable, the chat tool returns a structured error while the
MCP bridge remains available for its other tools.

Native Koru Bots use the same shared tool semantics through their workspace
boundary (`bots_workspace.rs`), exposing twenty-one workspace/chat tools alongside
their seventeen engine tools and `read_bot_memory` (thirty-nine total, within
the 128-tool session launch bound): `get_documentation`, `list_workspaces`,
`list_documents`, `search_documents`, `read_document`, `list_tasks`,
`list_task_lists`, `create_task`, `update_task`, `delete_task`,
`create_task_list`, `update_task_list`, `list_files`, `search_files`,
`get_file`, `read_file`, `list_chats`, `search_chats`, `read_chat`, plus the
narrowed native page writers `create_document` and `edit_document`. Workspace,
document, task and file reads are scoped strictly to the Bot's home workspace
with per-call authority and projection pre/post checks; chat reads are scoped to
the live Profile containing the Bot's home workspace, excluding private chats,
other Profiles and removed Profiles before pagination. Task-list operations and
standalone task operations (`task-list` and `koru-system` documents) work within
the Bot's home workspace, while updating or deleting a task embedded in a user
page requires edit authority on that page. Version history, mini apps, views,
hosted claims and other write tools remain unavailable to Bots.

## Access after a workspace moves

A person organizes workspaces under Profiles, and moves them; a hosted app
connection is granted either **Profiles** or **workspaces by UUID**
(root-catalog [TECHNICAL.final §3.9, §7.4](../../docs/features/root-catalog/TECHNICAL.final.md),
[ADR-000-rootcatalog](../../docs/decisions/ADR-000-rootcatalog.md)). The two
kinds behave differently when a workspace moves, and nothing about either is
a tool input.

- **A Profile grant follows current placement.** The connection reaches the
  live, Cloud-enabled workspaces the committed projection places under that
  Profile now. A workspace moved into a granted Profile joins the set with
  the projection commit; one moved out leaves it. The workspace's identity
  — its UUID, replica, incarnation, documents and blobs — is untouched by a
  move, so a document an agent created before the move is the same document
  after it.
- **A UUID grant stays attached.** The connection reaches that workspace
  wherever it is placed, including explicitly unassigned. It never learns
  which Profile holds it.
- **Neither grants more.** No grant yields a Profile catalog unit, a personal
  unit or anything outside the account's membership; a workspace-only client
  sees workspace UUIDs and documents and nothing keyed by a Profile or a user
  scope. Membership, lifecycle and Read / Read & edit still apply.
- **Re-evaluation between admission and execution.** The hosted executor
  asks its access resolver, before each tool that needs a content scope and
  once per `list_*` and `search_*` call, whether the session's set is still
  current, and runs the call under the current set. A UUID named in a call
  is therefore checked against *current* access: a workspace that left a
  granted Profile answers `permission_denied` on the next call even inside a
  long session, the same refusal an unselected workspace always had. A
  connection that is revoked or no longer entitled answers
  `authorization_revoked`.
- **Projection lag is pending, never a fallback.** When the service has
  admitted a move its projection has not committed, the workspace's grant is
  undecided. A call naming it answers `authorization_unavailable` with
  `details.reason: "placement_pending"` and `retry_after_seconds`; nothing
  was changed, and a retry is safe. Listings and searches leave it out until
  it is decided; no other workspace is served in its place and the hint of
  where it used to be is never used.
- **Nothing about Profiles in tool inputs.** No tool takes a `profile_id`,
  there is no organization or move tool, no compatibility adapter, and the
  published `tools/list` is unchanged by this rule
  (`no_tool_input_names_a_profile_personal_unit_or_user_scope`).

Local hosts are untouched: the desktop bridge and Koru AI have no resolver
and their access is what it was. The shared evaluation rule is
`koru_account_core::app_connections::resolve_workspaces`; the executor's seam
is `AccessResolver` on `RequestContext` (`crates/koru-mcp-server/src/access.rs`).

## Identities and document shape

Every id Koru stores or answers is a UUID of one distinct type, and one Store
document is one tree under its title node.

- `ProfileId`, `WorkspaceId`, Store `DocumentId`, `NodeId`, and `AttrId` are
  distinct UUID types. Their strings may look alike; their meanings are not
  interchangeable. A new node's id is minted by the server unless the client
  sends one ([New node ids](#new-node-ids)).
- `TreeID` is Loro-local and must never cross the MCP boundary.
- One Store document owns one Loro document. Its single root
  `Kind::Document` node is row 0 and its text is the document title.
- A file is a separate manifest entry of kind `file`; its opaque document has
  one root `Kind::File` blob node. It never opens as an editor document.
- The Store manifest carries the `DocumentId`, title copy, nesting, ordering,
  kind, and trash state without opening content.
- A body edit cannot insert, move, or remove the document root. Creating a real
  document goes through `create_document`, never `insert kind=document`.

Node IDs are stable across text edits, moves, imports, and ordinary concurrent
editing. A different ID means a structural operation deleted and recreated the
node; it is not normal CRDT behavior.

Text content is not itself the identity. `Enter` splits one node into two: the
existing ID remains on the left-hand node and the new right-hand node receives
a fresh ID. At byte offset zero that means the original text moves into the new
right-hand node while the old ID names the empty row above it. Merging or
removing blocks can likewise retire an ID. An MCP client must therefore reread
after a concurrent structural edit; `stale_node` returns the complete UUID and
`retry: read_document` rather than abbreviating the identifier.

Every operation that targets existing text carries its exact `expected` value,
including `move`, `remove`, and `set_done`. This matters when the old UUID still
exists after a concurrent split but now names the other half: Koru returns
`precondition_failed` rather than applying the operation to the wrong content.

### New node ids

A new node's id — an `insert`'s `node_id` in `edit_document` or in
`create_document`'s seed, `create_document`'s `root_node_id`, and
`add_image`'s `node_id` — is one of three things:

- **a UUID**, used exactly as given, as it always was;
- **left out**, and the server mints one; or
- **a local name**: any other string, such as `"intro"`. The server mints a
  UUID for it, and a later operation in the **same request** names the node
  by it, in `node_id`, `parent_id` or `after_node_id`.

`create_document`'s `root_node_id` left out with a seed is the local name
`root`, so the seed's inserts can say `"parent_id": "root"`.

Every answer that minted something carries `created`: each local name, and
each id left out under its operation's index (`"0"`, `"3"`), mapped to the
UUID minted for it — `{"created": {"root": "…", "q": "…", "1": "…"}}`. It
is absent when the request sent UUIDs only, which is exactly the request it
always was. A name lives for one request: it is rewritten to its UUID before
anything runs, nothing stores it, and the next request names the node by
the UUID in `created` or in a read. **Stored node ids are UUIDs either way**,
so this changes no stored format.

A name is usable only after the insert that defines it, is defined once, and
is never all digits (it would read as an index in `created`). A name used
first, one nothing defines, one defined twice, and a string that looks like a
UUID but is not one are each refused as `invalid_request`, naming the field
(`operations[2].parent_id`) and the name, and nothing is written. The last
rule keeps a mistyped UUID from silently becoming a new node.

## Typed blocks, text, and ordering

Reads return an exhaustive preorder tree. Each row carries its node id, parent,
derived ordinal, depth, kind, metadata, typed content, attributes, and text
runs; a `mermaid` code block also carries `diagram`, whether its text draws
([Diagrams](#diagrams)). The opaque `revision` is the precondition for a later
mutation.

`schema_version` is the document's Koru schema version as a reader should treat
it: an integer, always, and `1` for a document that records none. Recording none
is ordinary rather than damaged — a document the Store created starts as an
empty Loro document that the application seeds, and any version above 1 is
written only when content needing it is added. It is a fact about the document,
not about this server, and it is never `null`.

Structural writes name an existing parent and, when ordering matters, an
existing sibling through `after_node_id`. `null` means first. Numeric ordinals
are read-only projections and are never accepted for remote writes: concurrent
insertion makes a remembered number unstable while sibling identity remains
meaningful.

The live-edit operation vocabulary is `replace_text`, `insert`, `insert_inline`,
`move`, `remove`, `set_done`, `set_language`, `set_callout_look`, `set_mark`,
`set_heading`, `set_highlight`, `set_align`, `set_attribute`, `clear_attribute`,
`add_tag`, and `remove_tag`. The last four are described
under [Attributes and tags](#attributes-and-tags), and what `set_done` and a
`koru.due` write mean on a **task** is under [Tasks](#tasks).

**Inline formatting is `set_mark`.** A read reports a text node's `runs`, each
a byte range with `bold`, `italic`, `underline`, `strike` and `code` flags;
`set_mark` turns one of those five on or off over `start_utf8..end_utf8` of
`expected` — what Ctrl+B does to a selection, through the same `set_mark` the
editor calls. The range is UTF-8 byte offsets on character boundaries and may
not be empty: an empty range would write nothing, and a success that wrote
nothing is how a misspelt offset goes unnoticed. The text is untouched, so a
`replace_text` and the marks over the new text are two operations, in that
order and with the new text as the second's `expected`.

**A heading is `set_heading`.** `heading` is 1–6, the number a read reports as
`metadata.heading`, or `null` to return the block to body text. It is a
property of the whole block, so it takes no range, and it does not change the
text. A level outside 1–6 is refused rather than clamped. An insert and the
`set_heading` for that new block are two operations in one batch: the second's
`expected` is the text the insert wrote.

**A highlight is `set_highlight`.** It uses the same `start_utf8..end_utf8`
rules as `set_mark`. `highlight` is `yellow`, `green`, `blue` or `pink`, the
names a read reports on `runs`, or `null` to clear that range. Any other
spelling is an error: the theme would otherwise paint an unknown name as the
first swatch and the misspelling would look like a success. Other marks on the
same characters stay. The value marks a run also reports — `script` and
`size` — and links are read-only here for now.

The `insert` schema enumerates every accepted body kind: `task`, `paragraph`,
`quote`, `listblock`, `table`, `code`, `divider` and `callout` — not `contact`, which is
a root-level reference the `@` pill creates and no supported surface here
inserts (ADR-471). Operation variants are inlined in the published tool schema
so an MCP host need not resolve a private `$ref` to discover their fields. All
request objects deny unknown fields; a misspelling is an error, never a
successful no-op.

**A callout is a box, and the box is a subtree.** The `callout` node is a
container with no text of its own: a read reports it as `"kind": "callout"`
with an empty `content.text`, and its children — the paragraphs and list
blocks whose `parent_id` is the box — are its lines. Its look lives on the
box: `metadata.icon` (one emoji, or `null` for the default 💡) and
`metadata.colour` (an accent token — `red`, `orange`, `yellow`, `green`,
`teal`, `blue`, `purple`, `pink`, `gray` — or `null` for the default tint),
the same two metadata fields every other node reports. An `insert` of kind
`callout` creates the box under `node_id` and, when its `text` is non-empty,
a first paragraph inside it with that text, so one call still makes a
one-line callout; an empty `text` makes an empty box. To add more lines,
insert paragraphs or list blocks with the box as `parent_id`. A new callout
has the default icon and tint until `set_callout_look` changes them.

`set_callout_look` sets the look:
`{"op": "set_callout_look", "node_id": "<the box>", "expected": "", "icon": "⚠️", "color": "red"}`.
`node_id` is the box, never one of its lines, and `expected` is the box's own
text, which is empty. Each field stands alone: leave it out to keep it, send
`null` to restore the default (💡, the default tint), or send a value to set
it. At least one is required. `icon` is one emoji, stored in its fully
qualified spelling. `color` is one of `red`, `orange`, `yellow`, `green`,
`teal`, `blue`, `purple`, `pink` or `gray`, which a read reports as
`metadata.colour`; `colour` names the same field. A target that is not a
callout, an `icon` that is not one emoji and a `color` outside the nine are
`invalid_request` and write nothing, and a look the box already has writes
nothing either. `set_attribute` of `koru.color` is a different thing: a content
attribute on the node, reported under `attributes`, not the box's tint.

Text positions exposed by MCP are UTF-8 byte boundaries because that is what
the editor and returned runs use. Loro indexes Unicode scalars; conversion stays
inside `WorkspaceDoc` and its `_utf8` APIs. A tool must reject an offset outside
the current expected string or in the middle of a scalar.

## Creating a complete document

`create_document` has one semantic model and two useful forms. Omitting
`initial_operations` creates the ordinary Koru blank document: title root plus
one empty paragraph. Supplying `initial_operations` creates a complete body in
the same call. This is the efficient path for an agent generating twenty
paragraphs at once; it is not a second document format and it never accepts
Markdown or raw CRDT operations.

**Where it goes is `parent_document_id`.** Absent means the workspace root;
naming another document nests this one under it, which is the same relationship
Explore draws and the same one `list_documents` reports as `parent`. It is a
*manifest* relationship: nothing is inserted into the parent document's tree,
and a document is never a node inside another document. An unknown parent is
refused rather than quietly appended to the root, and the parent is part of the
request's retry identity — two creates differing only in where they go are two
requests, so one idempotency key across both is a conflict rather than a replay
that hands back a document nested somewhere else.

Both forms return exactly the same projection as `read_document`, including
`document_id`, `root_node_id`, `revision`, `schema_version`, and the exhaustive
`nodes` array. A caller can therefore treat successful creation as the first
read, immediately target returned node ids, and avoid a mandatory follow-up
call.

`kind` is absent or `page`; MCP does not create opaque file entries through
`create_document`. Files arrive through the blob/import seam so their bytes,
hash, metadata, root node, and manifest entry are committed consistently.

When `initial_operations` is present:

- it must be non-empty;
- `root_node_id`, the title node's id, is a fresh UUID, a local name, or left
  out, when the title node is the local name `root`
  ([New node ids](#new-node-ids));
- Koru does not add the default paragraph;
- each insert's `node_id` is a fresh UUID, a local name, or left out, and the
  server mints a UUID for each of the last two;
- only `insert`, `insert_inline`, `set_done`, `set_language`, `set_mark` and
  `set_callout_look` are legal;
- `parent_id` names the root or an earlier inserted node;
- `after_node_id` is `null` for first or names an earlier inserted sibling; and
- inline, completion, language, mark and callout-look operations can target only a
  node inserted earlier in the same array.

Forward references, duplicate ids, unknown fields, and edit-only operations
such as `replace_text`, `move`, or `remove` fail loudly. Operations execute in
array order as one creation. The result contains precisely the supplied body,
including nesting and inline objects.

`set_language` sets a code block's grammar (`"rust"`, `"py"`, …) and takes
`null` to restore auto-detect; on any kind other than `code` it is refused
rather than silently ignored, because an agent that believed it had labelled a
block would otherwise have no way to learn otherwise. `"mermaid"` is the one
language that changes what a block *is*: the block becomes a diagram, drawn
from its text ([Diagrams](#diagrams)).

**Seeding takes no attribute operation.** `set_attribute`, `clear_attribute`,
`add_tag` and `remove_tag` are live-edit operations only. This is a decision,
not an omission: a tag name has to be resolved against the workspace tag table
*before* the batch is applied, and `create_document` is the one call in this
surface that replays — so a seed carrying a tag would write to the tag table
for a document that may already exist. Create the document, then annotate it
with `edit_document`. `creation_does_not_offer_the_attribute_operations` pins
the absence.

Creation is content-first. The Store durably records the complete initial Loro
state and its retry record before adding the document to the workspace
manifest. A crash between those commits can leave hidden recoverable bytes, but
never a visible empty or half-created document. Retrying completes publication.

For retry safety, supply a UUID `idempotency_key`. Its scope is workspace plus
authenticated tenant/principal (the local desktop is one principal), and it is
retained for seven days. Replaying the same semantic request returns the
original document id and original success projection, even if the live document
has since changed. Reusing the key for different input returns
`idempotency_conflict`; after expiry the key may name a new request. Omitting
the key is convenient for interactive use but a caller retry after an unknown
transport outcome can create a duplicate. The retry identity is the request as
sent, so a request that left its ids out replays as itself, and the replay's
`created` names the ids the first call stored, not new ones.

## Adding an image

An image is two steps, and neither step puts the file in the model's context.

1. `create_image_upload` with `workspace_id` and an optional `name` (blob
   filename metadata, not a caption and not a path). The answer is
   `upload_id`, `expires_at` (Unix milliseconds, ten minutes from creation)
   and `upload`: `{ "method": "PUT", "url", "headers": { "authorization":
   "Upload <token>" } }`.
2. The uploader — the MCP client or a migration program, not the model —
   `PUT`s the raw bytes to `upload.url` with that header and
   `Content-Length`. The body is the file. There is no base64 and no chunked
   encoding. The token is not a store credential and not an account bearer.
3. `add_image` inserts a new block, or `replace_image` replaces the bytes of
   an existing image, naming `upload_id`.

```jsonc
{"workspace_id": "…", "document_id": "…", "base_revision": "<from the read>",
 "upload_id": "<from create_image_upload>",
 "node_id": "<a UUID you choose>",
 "parent_id": "<root_node_id>", "after_node_id": null,
 "caption": "Library"}
```

`replace_image` takes `workspace_id`, `document_id`, `base_revision`,
`upload_id` and the existing image's `node_id`. `caption`, when sent, sets
the name; omit it to leave the name.

- **The bytes are checked, not trusted.** The format and the size come from the
  file's header: PNG, JPEG, GIF or WebP, at most 8 MiB decoded, at most 40
  million pixels, and the pixel data must decode. Anything else — an SVG, a
  script, a truncated file — is refused and the upload stays incomplete.
  Nothing is written into the document.
- **The reference is the upload, not a hash you invent.** The same bytes `PUT`
  again return the same hash. Different bytes after a success are
  `upload_conflict`. An upload that has not been `PUT` is `upload_not_complete`.
  An expired one is `upload_expired`. Another workspace is
  `upload_workspace_mismatch`. Another principal is `permission_denied`.
  A host that cannot accept bytes answers `image_upload_unavailable`.
- **The document holds a hash, not the bytes.** The bytes go to the workspace's
  blob store, addressed by their content
  ([ADR-12](../../docs/decisions/ADR-001-025.md#adr-12--blob-bytes-never-enter-the-crdt)),
  and the image block carries that hash, the type and the pixel size.
  Storing the same bytes twice keeps one copy. `read_document` reports the
  block as `{"type":"blob","hash","mime","width","height","attributes"}` and
  the caption as `metadata.name`. `attributes` is the same list a text block
  carries, so a due on an image reads back. The tool answer is that metadata.
  It does not prove a device has drawn the pixels; that happens when the blob
  is on the viewing device.
- **Hosted Cloud storage.** Hosted MCP sends the same content hash through
  Cloud's blob allocation, byte upload and durable mapping used by devices.
  The API checks the live app connection and its workspace write access on the
  private control route. The `PUT` succeeds only after Cloud reports the blob
  durable, so another device can fetch the image by the document's hash.
- **Caption.** `caption` is `metadata.name`, the label a view shows instead of
  "Image N". It is not the blob filename (`name` on `create_image_upload`).
- **It is an edit.** It takes `base_revision`, and `add_image` places the block
  with `parent_id` and `after_node_id` exactly as an `insert` does. On a
  device it writes the same `mcp_before` and `mcp_after` history markers.
  Hosted answers carry no `history`. A stale revision is `revision_conflict`
  when the document does not already show this image.
- **Lost responses.** Send your own UUID as `node_id`. If that node already
  shows this upload's hash, the answer is `replayed: true` and no second image
  is inserted, even when `base_revision` is stale. A node id that already
  exists as something else is `duplicate_node_id` and nothing is written.
  An id the server minted is new on every call.
- **Hosted claims.** On the hosted catalog, `add_image` and `replace_image`
  take `claim_ids` the same way `edit_document` does. A hosted call with no
  claim check installed answers `claims_unavailable` and writes nothing.
- **What it does not do.** It does not add an image inside a seed
  (`create_document`), take a URL or a file path, fetch a remote image, or add
  a *file* to the workspace's file list. `list_files` and `read_file` are
  unchanged. `edit_document` still cannot send an image hash.

## Diagrams

A diagram is a `code` block whose language is `mermaid`. To write one, `insert`
a `code` block whose text is the Mermaid source, then `set_language` it with
`"mermaid"` — in one `edit_document` batch, or in `create_document`'s
`initial_operations`. Nothing else is needed and there is no diagram tool: the
text is the diagram, it draws in every open view as it arrives, and a read
tells you whether it drew.

**What draws today.** Flowcharts — a `flowchart` or `graph` header, in any
direction, `subgraph` groups included — sequence diagrams, with their
notes, activations and `loop`, `alt`/`else` and `opt` frames, and pie charts
(`pie`, with an optional `title` and `showData`). Every other
Mermaid kind (`gantt`, `classDiagram`, …) keeps its text and is shown as
text, with a note that it is not drawn. A flowchart draws up to **800 nodes**,
a sequence diagram up to **500 messages**, and a pie's slices count against
the node limit; over that the block shows its text. The node limit was measured (every generated flowchart of that size
lays out well within a page's open time; denser graphs can still be refused
by the layout engine's own work budget, which the view reports as too large);
the status below reports the count, so a client never has to know the numbers.

**Koru's theme and font decide how a diagram looks.** Styling and interaction
directives — `%%{init: …}%%`, `classDef`, `class`, `style`, `linkStyle` and
`click` — are ignored for drawing but preserved verbatim in the text, so a
source brought from elsewhere round-trips unchanged. Do not write them to
change the look; they have no effect on it.

### Reading whether a diagram draws

Every node projection this surface returns — `read_document`, the result of
`create_document`, and the `before`/`after` nodes in a
`compare_document_versions` change — carries one more field on a `code` node
whose `language` is `mermaid`: **`diagram`**, computed from the node's text as
read. No other node has it. It is a parse and a count, never a layout: it says
whether the block draws, not how large it is drawn. `edit_document` returns no
nodes, so read the document after an edit to see whether the change drew.

`diagram.status` is one of five values; the other fields depend on it:

| `status` | beside it | meaning, and what to do |
| --- | --- | --- |
| `draws` | `kind` — `flowchart`, `sequence` or `pie` — and its counts: `nodes`, `edges`, `groups` for a flowchart; `participants`, `messages`, `notes` for a sequence diagram; `slices` for a pie | The block draws. Nothing to do. |
| `not_parsed` | `line`, `message`, `code` | The parser could not read the text. `line` is the 1-based line of the error in the text as read, front matter included — for a missing `end`, the last non-empty line; `message` is the parser's own English; `code` is its stable diagnostic code. Fix that line with `replace_text` and read again. |
| `kind_not_drawn` | `kind` — the Mermaid type id, or `null` when the text opens with no diagram keyword | Not a kind Koru draws yet. The text stays and is shown as text; leave it, or rewrite it as a flowchart, a sequence diagram or a pie chart. |
| `too_large` | `kind`, `count` | Over the size limit. `count` is the nodes of a flowchart, the messages of a sequence diagram or the slices of a pie, and `0` when the source was too large to parse at all. Draw fewer boxes or messages, or split the diagram across blocks. |
| `empty` | — | The block has no text yet. Write the Mermaid source with `replace_text`. |

```jsonc
{"status":"draws","kind":"flowchart","nodes":10,"edges":12,"groups":2}
{"status":"draws","kind":"sequence","participants":4,"messages":12,"notes":2}
{"status":"not_parsed","line":7,"message":"Diagram parse error …","code":"merman.parse.diagram_parse"}
{"status":"draws","kind":"pie","slices":2}
{"status":"kind_not_drawn","kind":"gantt"}
{"status":"kind_not_drawn","kind":null}
{"status":"too_large","kind":"flowchart","count":1000}
{"status":"empty"}
```

The values are codes, not sentences — `status`, `kind` and `code` are stable
tokens to branch on — and only `message` is prose, the parser's own, because
it names the token the parser tripped on and nothing else could. A block with
`language` other than `mermaid` is never inspected, whatever its text holds:
to draw a flowchart that sits in a `code` block today, `set_language` it.

`draws` is a statement about the text: it parsed, it is a kind Koru draws, and
it is within the limits. One case lies outside it — a diagram within the limits
whose layout still takes longer than Koru allows shows as too large in the view
while this field says `draws`. The status is computed without laying out, which
is what keeps a read cheap, so that case is reported by the view alone.

## Inline objects

**A web link is `insert_inline` with `{"type": "link", "url", "label"?}`.** It
is a link pill — the same object a pasted link becomes — inserted at a byte
offset, so it adds a caption to the text rather than turning words already
there into a link; to link existing words, replace them with the pill. The
scheme is an allowlist (`http://`, `https://`, `mailto:`): `javascript:`,
`file:`, `data:` and anything else is refused with the reason, as is an address
over 2,048 characters or one with spaces or control characters.

**Alignment is `set_align`**, an operation on a block: `start`, `center` or
`end`. `start` is the default and is stored as no value, so setting it on an
aligned block puts the block back as the editor leaves a new one. An image has
no text to compare, so its `expected` is not checked.

An inline object is an attribute rendered over one invisible U+2060 anchor in a
text node. Internally it comprises:

1. an `Attr` stored in the node metadata;
2. a semantic role such as `document`, `due`, or `link`;
3. a typed `AttrValue`;
4. the anchor character in `LoroText`; and
5. the non-expanding pill mark that connects the anchor to the attribute id.

Those five pieces are one semantic object. MCP must never expose separate
`set_attr`, `insert_anchor`, or `mark_text` calls. The public operation is
`insert_inline`; the bridge implements it through `insert_pill` or a higher
semantic model helper so rollback, formatting inheritance, attribute cleanup,
and Unicode conversion remain correct.

A `/document` object is **not** a nested `Kind::Document`. It is a labelled
`AttrValue::Document` whose `DocumentReference` stores the stable Store
`document_id` and an optional `node_id`. It never stores the document's current
profile or workspace; activation resolves the current location through the
Store, so a later move does not break or retarget the object.

**`node_id` is caller-asserted.** It names one block inside the target — the
same deep link the `@` picker's `#` writes — and the bridge checks that it is a
UUID and nothing more. Proving the block lives in that document would mean
loading the document's CRDT state, which the inline context has not got; and an
unresolvable node degrades to opening the document, which is what a stale
reference already promises. A `node_id` that is not a UUID is refused, because
it names nothing at all.

An `attachment` inline object uses the same routed-reference mechanism but
accepts `file_id` from `list_files`/`search_files`. Its role is `attachment`,
its fallback label defaults to the filename, and it points at the file entry's
root. Do not insert `kind=file` into a document body.

## Attributes and tags

An **attribute** is a typed value stored under a key on one node — a due date,
a priority, an accent color, a tag, or a key the workspace defined for itself.
`read_document` reports every one of them in each text node's `attributes`
array as `{attribute_id, role, label, value}`, where `role` **is** the key.
Four operations write them, and all four are node-addressed and carry the
node's exact `expected` text like every other edit:

```jsonc
{"op":"set_attribute",   "node_id":"…", "expected":"Ship it",
 "key":"koru.due",       "value":{"type":"date","value":"2026-08-30"}}

{"op":"clear_attribute", "node_id":"…", "expected":"Ship it",
 "key":"koru.priority"}

{"op":"add_tag",         "node_id":"…", "expected":"Ship it", "tag":"fun/home"}

{"op":"remove_tag",      "node_id":"…", "expected":"Ship it", "tag":"fun/home"}
```

**The value shapes are exactly the ones a read reports**, so a value taken off
one node can be written onto another without being understood:

| `type` | fields | notes |
| --- | --- | --- |
| `date` | `value` | strictly `YYYY-MM-DD`, never an instant |
| `datetime_floating` | `wall` | `YYYY-MM-DDTHH:MM:SS`, no zone — a *personal* time |
| `datetime_zoned` | `instant_ms`, `timezone` | an instant plus an IANA zone name — a *shared* time |
| `text` | `value` | also how a `select` token and a `koru.tag` id are spelled |
| `number` | `value` | |
| `bool` | `value` | |
| `url` | `value` | |

The three temporal shapes are three types and never one with an optional zone;
[`TIME.md`](../../docs/architecture/TIME.md) and ADR-183 say why, and this contract does not restate
it. The two shapes a read emits that are **not** writable here are `document`
and `ref`: those are inline objects, written with `insert_inline`, which builds
the anchor and mark that make them one semantic thing.

**Validation belongs to the model, and its refusals reach the wire intact.**
Whether a value fits a key is decided by that key's definition, not by this
bridge: `koru.due` is shared and takes a `date` or a `datetime_zoned` — a
`datetime_floating` is refused; `koru.priority` and `koru.color` take one of
their own tokens; `koru.plan` is personal and never lands on a shared node at
all. A value that does not fit is `attribute_rejected` with `{key, why}`; a key
nothing defines is `unknown_attribute` with `{key}` — on `clear_attribute` too,
because a misspelled clear that answered *nothing was there* would be
indistinguishable from a real one. Clearing a key the node genuinely does not
carry is a no-op that writes no operation, so it costs the person at the
keyboard no undo step.

**A tag is named, not spelled as a UUID.** `add_tag` and `remove_tag` take
`tag` — a name, `parent/child` for a path, folded case-insensitively for
identity and preserved as typed for display — or `tag_id`, the id form a
`koru.tag` value already carries. Exactly one of the two. `add_tag` resolves
with create-or-reuse: a name that already answers reuses that record and writes
nothing, and a new `fun/home` creates `fun` as well, so the parent is a real
tag in its own right (ADR-185). `remove_tag` **never writes to the tag table**:
a name nothing answers to removes nothing and creates nothing.

Two consequences worth knowing before relying on either. The tag table and the
custom attribute definitions live in the workspace's hidden `koru-system`
document, so a batch naming a tag or a custom key opens a second document —
which is why a batch naming neither does not, and an ordinary text edit stays
one round trip. And **a batch that fails validation creates no tag**: names are
resolved twice, first against a copy of the tag table so the batch can be
checked with real ids, and again into the table itself only once the whole batch
has been proved. A `/`-path's parents wait with it, and so does the
registration of a `koru-system` document for a workspace that has never held a
tag. Nothing is left behind by a rejected batch, and a successful one creates
each tag exactly once (ADR-190, amended).

## Tasks

A **task** is an ordinary node that carries the task marker, or one that
carries a deadline: a due date *is* a task, so there is no separate object to
create and no `create_task` here. This surface therefore names no new edit
operation — `update_task` ([below](#changing-a-task)) is these same
operations, addressed by a `list_tasks` row. Four of the ones it has mean
something more when the node they point at is a task, and each reaches
exactly the same outcome the desktop reaches from the same gesture — the same
lifecycle, the same cascade, the same reopening. Only the attribution differs. The third is `move`: moving
unfinished structural work under a completed task reopens that task (reason
`unfinished_child_added`), exactly as dragging it there in the app would, and
moving a structural child out of a task records its departure.

**And the fourth is `insert`**, for the same rule read the other way round:
work does not have to be moved under a completed task to reopen it, it only has
to appear there. Inserting an unchecked item into a completed task's checklist
reopens that task, reason `unfinished_child_added`, exactly as pressing Enter in
it would. A node inserted anywhere else costs nothing and says nothing: a
paragraph under a task is a note rather than work, and a row with no completed
task above it has no chain to reopen.

**`set_done` on a task is the lifecycle.** It completes the task or reopens
it, which is more than moving a checkbox: completing checks every checkable the
task contains and completes every task nested below it, as one atomic change;
reopening never cascades downward, and it reopens any completed task above the
one it touched. The checkbox follows in the same change, so a read afterwards
reports both. **On a plain checklist item `set_done` is unchanged**: the box
moves, and the node gains no task, no lifecycle and no marker. There is no way
to ask for one meaning and get the other — the target decides, because the two
are not the same thing.

**`set_attribute` with `koru.due` creates the task it dates.** The request is
unchanged and the value shapes are the ordinary ones; what happens underneath
is that a node that was not a task becomes one, in the same atomic change as
the deadline, and a read afterwards reports the marker beside the due.
`clear_attribute` of `koru.due` takes the deadline away and **keeps the task** —
a task that existed only because of its deadline does not evaporate when the
deadline goes. Setting `koru.priority` creates nothing: priority is an ordinary
content attribute, and a priority on a plain row is a plain row with a
priority.

**Not every kind can carry task state.** A task lives on a paragraph — which is
what a checklist item is — a `task` node, a document, an image or a file.
`quote`, `callout`, `listblock`, `table`, `code`, `canvas` and `divider` cannot,
and a deadline aimed at one of them is refused rather than quietly dropped:

| Attempt | Error | `details` |
| --- | --- | --- |
| `set_attribute` or `clear_attribute` of `koru.due` on an excluded kind | `task_rejected` | `{node_id, why:"kind_not_capable"}` |
| `set_attribute` or `clear_attribute` of `koru.task` or `koru.task_state` | `attribute_rejected` | `{key, why}` |

`why` is a token rather than a sentence, so a client can branch on it. A
refusal writes nothing: the batch is proved against a fork before the live
document is touched, so a rejected task operation leaves the document exactly
as it was, like every other rejected operation here.

The second row is the one worth reading twice. The marker and the canonical
lifecycle are **readable** — `read_document` reports them like any other
attribute — but they are not writable through a generic attribute door, by
anyone, including this bridge. Their invariants are the cascade, the checkbox
mirror and the reopen rule, and a raw write would be a second authority on all
three. Write them by meaning instead: `set_done` for the lifecycle, `koru.due`
for the deadline.

`remove`, `move`, `set_align`, `set_done`, `set_attribute` and
`clear_attribute` work on an image: a block with no text has nothing for
`expected` to compare, so send an empty string. An operation that edits text
still carries that text. An image or a file can be a task in Koru. Making one
from here is refused.

**A task change made through MCP is attributed to the MCP client.** Task
mutations append activity — created, completed, reopened, due changed, and the
child events a structural change produces — and every entry this bridge
produces carries the agent identity `mcp`, where the same change made in the
app carries the person's. Every entry of one operation shares one correlation
id, so a cascade reads as one thing that happened rather than five. The append
is **best effort and happens after the durability acknowledgement**: a task
change that reached the disk is never rolled back because its activity entry
did not, and an entry is never retried or written later to make a history look
complete. Attribution is a record, not a permission: it does not widen or
narrow what a client may do, and nothing in this surface branches on it.

### Listing what is outstanding

`list_tasks` answers *what should I do next* across workspaces — or across every
workspace this session can reach, when `workspace_ids` is absent or empty. It
reads the store's read model: **no document is opened to build a page**, which
is why it can span a whole corpus, and why the answer trails a live edit rather
than blocking on one. It requires `read_documents`, like every other read here.

```jsonc
{"workspace_ids": [],              // empty lists everywhere this session reaches
 "lifecycle": "open",              // open (default) | completed | all
 "due": {"dates":    {"before": "2026-09-08"},
         "instants": {"before_ms": 1788998400000}},
 "min_priority": "high",           // low < medium < high < urgent
 "list": "0193…000a",              // a koru.list id, never a name
 "include_trashed": false,
 "sort": "due",                    // due (default) | priority | modified
 "limit": 100,                     // clamped to 1..=500
 "cursor": null}                   // next_after from the previous page
```

Every field is optional and absence means no constraint; filters compose with
**AND**. Unknown fields are errors, as everywhere else here — a misspelled
`min_priority` that were quietly dropped would answer a different question and
still look like an answer.

**The due window is stated per temporal type**, for the reason a
`search_documents` attribute filter is: Koru has three temporal types, not one
with a nullable timezone. `dates` compares calendar days and floating wall
clocks; `instants` compares zoned instants in epoch milliseconds. Naming only
`dates` leaves every timed deadline out of the answer.

`min_priority` reads in the semantic order `low < medium < high < urgent`, never
the alphabetic one. `list` is a `koru.list` **id**, because the workspace's list
table owns names and renaming a list must not change what a saved query matches;
an id nothing names matches nothing.

A row is a **node**, and carries what a client needs to act on it without a
second request:

```jsonc
{"tasks": [
   {"task": "task:<workspace>:<document>:<node>",
    "workspace_id": "…", "document_id": "…", "node_id": "…",
    "node_kind": "paragraph",           // or task, document, image, file
    "title": "Ship the report",
    "breadcrumb": "Specifications / Meeting notes",
    "lifecycle": "open",                // or completed
    "due": {"type": "date", "value": "2026-09-04"},
    "priority": "high",
    "list": "0193…000a",
    "document_trashed": false,
    "in_trash": false}],
 "updating_workspaces": [],
 "next_after": null,
 "restarted": false}
```

The `task:` reference is the row's identity, its pagination cursor, and the
subject its activity is filed under; the three ids beside it are what
`read_document` and `edit_document` take, spelled out so a follow-up call never
begins by parsing a string. **`due` is the same shape `read_document` reports
and `set_attribute` accepts** — one of the three temporal shapes — so a deadline
read here goes straight back through the edit door with no translation.
`due`, `priority` and `list` are **absent** rather than empty when the task
carries none: a marked task needs no date, and `""` would read as something
somebody wrote.

**Two trash flags, answering different questions.** `document_trashed` is the
document-level answer, inherited down the document tree, and those rows are
*flagged, never hidden*, because a restore has to be able to find them.
`in_trash` is the node-level answer — the task sits in its own document's bin —
and rows like that come back only when `include_trashed` asks for them. Both
true means both things happened.

**Paging is a keyset, never an offset.** Pass the previous page's `next_after`
as `cursor`; an absent `next_after` is the end of the list. When the row that
cursor names no longer matches the filter — completed, removed or binned between
pages — the answer is page one again with `restarted: true`, so a client can
tell a fresh list from a continuation instead of silently drawing the first page
twice. An offset would repeat or skip a row every time anything was inserted
above it.

**`updating_workspaces` is named rather than waited for**, exactly as
`search_documents` does it: the projector is debounced, so a task created a
moment ago may not be a row yet. An empty list means every workspace in scope
has reached the read model. There is no separate `indexing` flag here because
it would be that same list said twice.

To change what a list reports, use `update_task` (below), or `edit_document`:
`set_done` for the lifecycle, `set_attribute` of `koru.due` for the deadline,
`koru.priority` for the priority.

### Task lists and standalone tasks

Tasks do not require a user document. A workspace keeps standalone tasks in a
hidden `task-list` document and keeps its named task lists in the hidden
`koru-system` document:

- **`list_task_lists`** lists all live task lists in a workspace in rail order,
  returning each list's `list_id`, `name`, `color`, `parent_list_id`, and
  `order`.
- **`create_task_list`** creates a task list with `name`, optional swatch
  `color` (`red`, `orange`, `yellow`, `green`, `teal`, `blue`, `purple`,
  `pink`, or `gray`), and optional `parent_list_id`. If a live sibling already
  has the same folded name, it returns that existing list with `created: false`
  without modifying it.
- **`update_task_list`** renames a task list (`name`) and/or sets or clears its
  swatch `color` (`null` clears to default). Tasks store `list_id`, so renaming
  a list updates every task in it automatically.
- **`create_task`** plants a standalone task directly in the workspace without
  creating a page. It takes `workspace_id` and `title`, with optional `due`,
  `priority`, `list` (a `list_id`), `color`, `tags`, `today` (`true` pins to
  Today), and `done`.
- **`delete_task`** permanently deletes one task (standalone or inside a
  document) by a `list_tasks` row's `workspace_id`, `document_id`, `node_id`,
  and `expected` title.

### Changing a task

`update_task` changes one task (standalone or inside a document) by the
identity a `list_tasks` row carries, so a bridge serving the `tasks` toolset
alone can complete, rename, color, pin to Today, or move what it lists:

```jsonc
{"workspace_id": "…", "document_id": "…", "node_id": "…",   // the row's ids
 "expected": "Ship the report",                              // the row's title
 "title": "Publish the report",                              // optional rename
 "done": true,                                               // or false: reopen
 "due": {"type": "date", "value": "2026-09-11"},             // null: no deadline
 "priority": "high",                                         // null: none
 "list": "0193…000a",                                        // null: no list
 "color": "teal",                                            // null: default
 "today": true}                                              // pin/unpin Today
```

- **It is `edit_document`, not a second door.** The changes become the
  operations described above — `set_attribute` or `clear_attribute` of
  `koru.due`, `koru.priority` and `koru.list`, then `set_done` — and run as one
  atomic batch through the same validation, task commands, cascade, history
  markers (`mcp_before`, `mcp_after`), durability wait and activity
  attribution. `done` is therefore the lifecycle, with its cascade, and
  clearing `due` keeps the task.
- **Each change is absent, `null` or a value**: absent leaves it, `null`
  clears it (`due`, `priority` and `list`; `done` is `true` or `false`), a
  value sets it. At least one is required. `due` takes the two shapes a
  deadline has — `date` `{value}` or `datetime_zoned` `{instant_ms, timezone}`
  — exactly as a row reports it; `priority` is `low`, `medium`, `high` or
  `urgent`; `list` is a `koru.list` id. A value that does not fit is the
  model's own `attribute_rejected`, as in an edit.
- **No `base_revision`; `expected` is the precondition.** `list_tasks` reads
  the store's read model and opens no document, so it has no revision to hand
  back, and asking for one would send a tasks-only agent to a tool its bridge
  does not serve. `expected` is the row's `title` — compared with the node's
  text by the read model's own rule, trimmed, so the title a row reports is
  the title that matches — or the node's exact text from `read_document`. The
  server reads the document, checks `expected`, and edits at the revision it
  read. An image or a file has no text, so `expected` is ignored there, as in
  an edit.
- **Refusals name `list_tasks` as the retry**, in `details.retry`. A task
  whose text changed since it was listed is `precondition_failed`; a `node_id`
  the document no longer holds is `stale_node`; a node that is not a task is
  `invalid_request` — `update_task` changes tasks and never makes one, which
  `edit_document`'s `koru.due` does. The read model trails an edit, so a list
  taken a moment after a change can still report the old title;
  `updating_workspaces` names a workspace that is behind. Every refusal writes
  nothing.
- **It answers what changed**: the edit's `revision` and `history`, and
  `task` — `workspace_id`, `document_id`, `node_id`, `title`, `lifecycle`,
  `due`, `priority` and `list` in a row's names and shapes, read from the
  document after the edit, since the read model has not caught up yet.
- It requires `edit_documents`, like every mutation here.

### Two limits on tasks through this surface

Both are limits of the surface rather than of tasks, and both are deliberate
this release:

- **There is no remove-from-tasks operation.** A task can be created from here
  (a `koru.due`), completed and reopened (`set_done`), re-dated and un-dated
  (`clear_attribute` of `koru.due`, which keeps the task). Taking the *task*
  itself away — clearing the marker and the canonical lifecycle, with the
  cascade that implies — is a Koru gesture with no MCP door, for the reason the
  attribute table above gives: the marker and `koru.task_state` are readable
  and are not writable through a generic attribute door by anyone, this bridge
  included.
- **An image or a file cannot be made a task from here.** `set_attribute` of
  `koru.due` on one that is not already a task is refused. One created in the
  editor is listed, read, completed (`set_done`) and re-dated
  (`set_attribute` or `clear_attribute` of `koru.due`) through here, with
  `expected` empty.

## Searching

`search_documents` answers a question across a workspace — or across every
workspace this session can reach, when `workspace_id` is absent — and is the
only way to find content without reading documents one at a time.

```jsonc
{"workspace_id": "…",              // absent searches everywhere
 "text": "quarterly",              // words to match; may contain #tag
 "tags": ["fun/home"],             // names, not ids; matches descendants
 "attributes": [
   {"key": "koru.due", "op": "before", "values": ["2026-09-10"],
    "numeric_values": ["1788998400000"],        // the same edge, as an instant
    "kinds": ["date", "datetime_zoned"]},
   {"key": "koru.priority", "op": "is", "values": ["high"],
    "kinds": ["text"]}],
 "limit": 50}
```

A hit is a **node**, not a document: the answer names the workspace, document
and node, with a snippet and the spans that matched inside it. Every filter is
node-scoped, so `text: "Hello"` with a `#fun` tag filter finds a line that
both reads *Hello* and carries `#fun` — not a line reading *Hello* in a
document that mentions `#fun` somewhere else.

Filters compose with **AND**: a node must satisfy all of them.

### Read the definitions rather than guessing a key

**The `search_documents` response does not carry them yet.** This section
used to say every response carries `definitions` and `tags`; the handler has
never attached either ([BACKLOG.md](../../docs/mcp/BACKLOG.md)). Until it does, take a key
from what `read_document` reports on a node — its `role` — rather than
inventing one. A workspace
defines its own attributes, so `user.effort` may exist here and nowhere else,
and a key you invented matches nothing while looking exactly like an empty
result.

### Every attribute has a type, and a filter names the kinds it applies to

`kinds` is required. It says which stored shapes the filter compares against,
and a value of any other kind does not match:

| kind | what it holds | compared as |
| --- | --- | --- |
| `date` | `2026-09-10` — a calendar day | ISO text |
| `datetime_floating` | `2026-09-10T17:00:00` — a wall clock, no zone | ISO text |
| `datetime_zoned` | an instant, with the zone it was meant in | number (epoch ms) |
| `number` | any number | number |
| `bool` | `true` / `false` | text |
| `text`, `select`, `ref`, `url` | a token, an id, an address | text |

**The three temporal types are three different questions.** A deadline set as
*August 30* is a `date`; the same deadline set as *August 30, 5 pm* is a
`datetime_zoned`. They are never converted into one another — a calendar day
means the same day to everybody, while an instant is a moment — so a window
naming only `date` silently omits every timed deadline.

> **The mistake to avoid.** `{"key":"koru.due","op":"before",
> "values":["2026-09-10"],"kinds":["date"]}` looks like *everything due before
> the 10th* and is really *everything due before the 10th that was set without
> a time*. Name both kinds, and give the instant bound in epoch milliseconds as
> `numeric_values`: two filters cannot express it, because filters are ANDed
> and no value is both a date and an instant — one filter naming both kinds is
> the OR.

**`numeric_values` is the bound for the kinds that compare as numbers**, and it
is positional: same count, same order, same meaning as `values`. Give it
whenever `kinds` names `datetime_zoned` beside a text kind, because the two are
compared through different columns and an ISO date is not a number — leave it
out and the instant half of the window is dropped, silently. Omit it when every
named kind compares the same way (`user.effort` over `["number"]` needs only
`values`). **You compute it, because you know which zone the question is being
asked in**; the store has no answer to that.

A filter that names no kinds is **refused**, with the kinds it could have
named. An empty answer would have been indistinguishable from a workspace with
nothing in it.

### Operators

| `op` | `values` | meaning |
| --- | --- | --- |
| `is` | one | equal to it |
| `one_of` | any number | equal to any of them |
| `before` | one | strictly less than it |
| `after` | one | greater than **or equal to** it |
| `between` | two | `[first, second)` |
| `exists` | none | carries this key at all |
| `missing` | none | does not carry it |

Ranges are half-open, which is what makes adjacent windows partition a range
without overlapping: *before the 10th* excludes the 10th, *after the 10th*
includes it.

Text comparison folds case and accents the way the word search does, so
`"HIGH"` and `"high"` are one question. The ISO forms are unaffected by
folding, so date ordering is exact.

### `#tag` inside the text

A `#word` in `text` is lifted out and applied as a tag filter — it is not
searched for as a word, does not affect ranking, and matches its descendants
(`#fun` finds `#fun/home`). Passing `tags` explicitly does the same thing and
is clearer from a program; both work, and they combine.

### Two honest signals

- `indexing: true` means a workspace in scope has not finished indexing, so
  the answer may be incomplete. **This is not "no results"** — ask again
  shortly rather than concluding the content is absent.
- `total_is_partial: true` means more pages exist beyond `limit`.

## Files

Workspace files are reached through their own tools — `list_files`,
`search_files`, `get_file`, `read_file` and `ensure_file_note` — never through
`list_documents`.

`list_documents` returns page entries only in `documents`, and the
workspace's Koru folders in `folders` ([Koru folders](#koru-folders)).
`list_files` returns first-class
workspace file metadata: `file_id`, `name`, `mime`, `size`, `hash`,
`root_node_id`, `note_id`, and `parent` for a file kept in a
[Koru folder](#koru-folders). `search_files` applies a case-insensitive
filename fragment and caps results at 200; `get_file` reads one metadata
record. None returns file bytes.

### A file's note

A file may carry **one note** — an ordinary document attached to it
([ADR-277](../../docs/decisions/ADR-276-300.md#adr-277-filenote--a-files-note-is-its-own-document-registered-as-the-files-manifest-child)).
`note_id` on a file payload is the note's document id, or `null` when the file
has none. Notes never appear in `list_documents`; they are discovered through
their file and through `search_documents`.

`ensure_file_note` takes `workspace_id` and `file_id` and answers `note_id`
plus `created`. It is idempotent: the same call serves *Add note* and *Open
note*, and `created` reports which just happened. A non-file `file_id` is the
store's refusal surfacing as the tool's error. The returned note is a document,
so `read_document` and `edit_document` apply to `note_id` directly. A note no
app has opened yet is an empty document — the store registers it without a
content root, which the first opener seeds (ADR-80), and `read_document`
refuses it until then exactly as it refuses any unseeded document.

`read_file` accepts `file_id`, optional byte `offset`, and optional `length`.
One call returns at most 1 MiB as standard base64 plus `total_bytes` and `eof`;
continue at `offset + length` until `eof`. The hash is metadata, never a public
filesystem path.

## Koru folders

A workspace's Library holds **folders of its own**: where pages, files and
other folders are kept in Koru, stored with the workspace and synced with
it. They are not folders on a disk.

`list_documents` answers them in `folders`, beside `documents`: every folder
of the workspace, **one with nothing in it included**, each with the fields a
document has — `id`, `parent?`, `ordinal`, `title`, `kind` (`folder`) and
`trashed_at?`. A document or a folder whose `parent` is a folder's `id` is
inside that folder; without `parent` it is at the top of the Library. The
tree is read from the two lists together, with no document opened.

Added on 2026-12-22 by the user's decision. Until then a folder was known
only as the `parent` of the pages in it: one with no page in it was not
named by anything, and no folder had a name an agent could say. `documents`
is unchanged and still lists pages only, so nothing that read it reads
differently. The two descriptions that say this added 149 bytes to the
published list, inside every budget.

A file says where it is kept the same way: `list_files`, `search_files` and
`get_file` answer `parent`, the folder's `id`, for a file in a folder.

A folder is not a document: `read_document` and `edit_document` refuse its
id, as they refuse a file's, and `search_documents` answers no hit for one.
A new page goes into a folder by naming the folder's `id` as
`create_document`'s `parent_document_id`. Making, renaming and moving
folders stay with Koru's own windows.

## Folders on disk

A workspace can hold folders on this computer (in Koru, *External folder…*).
These are a different thing from the [Koru folders](#koru-folders) above:
their files stay on the disk and are read where they are.
They are **readable through MCP, and writable only where their owner says
so**. Each folder has its own *MCP access*, set from the folder's menu in
Koru: *Read*, where every folder starts, or *Read and write*. The setting is
the person's alone; no tool changes it.

`list_external_folders`, `list_external_folder`, `search_external_files` and
`read_external_file` list, search and read any folder of the workspace.
`write_external_file`, `create_external_folder`, `rename_external_entry` and
`recycle_external_entry` change a folder whose access is `read_write`; in any
other they answer `folder_read_only` and nothing on disk changes. Nothing
deletes permanently. They are the `folders` toolset, on by default. A hosted
Koru has no disk; its answer is `external_folders_unavailable`.

`list_external_folders` takes `workspace_id` and answers the folders that
workspace holds and can reach now: `folder_id`, `name`, `path` — the
folder's place on this computer — and `access`, `read` or `read_write`. A
folder whose disk is missing or not yet allowed is left out.

Every other tool names a place as `folder_id` plus `path`, **relative to the
folder with `/` between names**; an empty or absent `path` is the folder
itself. A `path` that is absolute, names a drive or contains `..` is
`invalid_request`, and so is a `folder_id` that is not one of
`workspace_id`'s folders. A path inside the folder that leaves it through a
link is refused by Koru as it is for the person.

- `list_external_folder` answers the entries directly inside: `name`,
  `path` (ready to pass back), `kind` and `bytes`.
- `search_external_files` takes `workspace_id`, `query` and `limit` (at most
  100, default 50) and searches names and file text in every folder of the
  workspace; each hit carries `folder_id` and `path` for
  `read_external_file`.
- `read_external_file` reads up to 1 MiB from `offset` (default 0), as
  `read_file` does; it answers `text` when those bytes are UTF-8 and
  `base64` otherwise. Continue from `offset + length` until `eof`. Its
  `fingerprint` names the whole file as it was read, whatever part the call
  answered.

The four that change something take a `path` that names an item inside the
folder; the attached folder itself is not created, renamed or moved from
here.

- `write_external_file` takes `text`, the whole file as UTF-8, at most 1 MiB
  and 20,000 lines. **A file that exists is saved only over what was read.**
  Without `fingerprint` the call creates a new file, and a name that is
  taken is `already_exists`. With the `fingerprint` that `read_external_file`
  answered it saves over that file, and a file changed since then is
  `changed_on_disk`: read it again and decide again. The answer carries the
  new `fingerprint`, which the next save takes. The folder the file goes in
  must exist.
- `create_external_folder` makes an empty folder at `path`. Its parent must
  exist, and a name that is taken is `already_exists`.
- `rename_external_entry` takes `new_name`, one name with no `/` in it. The
  item stays in the folder it is in and never replaces another; to put a
  file somewhere else, write it there and recycle the old one.
- `recycle_external_entry` moves a file or a folder, with what is in it, to
  the operating system's Recycle Bin, where the person can restore it.

A change that may have happened is not tried twice: when the answer to one
of these four is lost, the tool reports the failure, and listing the folder
again says what is there.

Creating a folder, renaming and the Recycle Bin are available where Koru
itself offers them for a folder on disk, which is Windows today; elsewhere
they answer `capability_unavailable`.

The bridge reaches the folders through the Koru Agent on a connection of its
own, which asks for `directory_roots.read` and `directory_roots.agent_write`
and nothing else. An ordinary session of this user may ask for both. The
second opens nothing by itself: the Agent takes a change only in a folder
set to *Read and write*, and attaching a folder, detaching one and the
setting itself stay with Koru's own windows.

### Bots and Koru chats

**One setting covers every caller.** A Bot — a Routine's Bot included — and
a Koru chat have the same eight tools and meet the same *MCP access*: they
read any folder of a workspace they may work in, and change one only when
its owner set it to *Read and write*.

They run inside the Koru Agent, so they reach the folders in process,
through the handlers the routes run and as a caller holding the same two
scopes the bridge asks for. Which workspace a call may name is decided
before that, as for every other tool: a Koru chat by the workspaces it was
granted, a Bot by its Task. A Bot's own access setting limits the pages it
edits and says nothing about folders: for a folder, its *MCP access* is the
one setting that counts.

A Bot is told why a change was refused. Where the folder or the file said
no and nothing changed — `folder_read_only`, `changed_on_disk`,
`already_exists`, `not_found` and the like — the answer is
`{"status": "refused", "code", "message"}` rather than a bare failure, so
the Bot can tell its person what to change. A Koru chat reads the same
message in the tool's error.

## Indexed document search

`search_documents` searches indexed page content without opening every Loro
document. `query` is matched against document titles, blocks, attributes, and
breadcrumbs. Optional `kinds` constrain matching Koru block kinds;
`lifecycle` is `live` by default and may be `trash` or `all`; `sort` is
`relevance` by default and also accepts `observed_modified` or
`last_used_workspace`. `page_size` is clamped to 1–200 and `next_offset`
continues the indexed candidate stream.

`workspace_ids` may narrow the call. Empty means all workspaces authorized for
this caller, not all workspaces in Store. The result contains page and note
hits — a note is the one document attached to a file, found here like any page;
file and workspace hits are omitted. A page can consequently contain fewer
hits than `page_size`, while `next_offset` still advances over the underlying
candidate stream. Each hit carries stable workspace, document, and optional
node IDs plus the semantic field, kind, title, breadcrumb, snippet, match byte
spans, lifecycle, score, and observed local timestamps. Search may be
temporarily behind; `updating_workspaces` reports that state rather than making
the call wait without bound.

The query is sent in a request body and is not written to logs, tool audit,
chat metadata, or the recent-query list. MCP search does not record navigation.

## Chat tools

`list_chats`, `search_chats`, and `read_chat` expose the same read-only catalog
to a connected MCP assistant and to Koru AI's own agent. All three are
read-only, non-destructive, idempotent, and closed-world operations, so they do
not require mutation approval.

A chat is public to tools by default. Marking it **Private chat** removes it
from tool listing and search and makes direct reads answer exactly as a missing
chat does. The user's transcript, history list, and ordinary Koru search still
show private chats. An agent may always see its own calling chat, even when
that chat is private; an external MCP call has no calling-chat exemption.
Branching snapshots the source chat's privacy setting. Message-block context
uses the same rule, so a request cannot smuggle a block from another private
chat into a provider prompt.

A chat of a Profile removed from this computer is hidden from all three tools,
and from every other surface, from the moment of removal: it is not listed or
found, and `read_chat` answers `chat_not_found`, as for a missing chat. It
stays on the device, untouched, and is back as soon as the Profile is
restored; if the Profile is not restored within 30 days, the chat is deleted.
If the AI service cannot ask the Store which Profiles are removed, the tools
answer a retryable `ai_storage` error rather than show anything.

`list_chats` is ordered by most recent update and accepts an optional decimal
offset `cursor` plus `page_size` (default 50, maximum 200). It returns chat id,
title, terminal-message count, timestamps, and `next_cursor`.

`search_chats` searches finalized response blocks with the same ranking and
snippet behavior as Koru's chat search. It accepts `query`, optional offset
`cursor`, and `page_size` (default 20, maximum 200), and returns composable chat
and message ids. Privacy is applied in the database query so paging cannot skip
or leak hidden results. Search queries, chat titles, snippets, and results are
not written to logs or tool audit.

`read_chat` accepts `chat_id`, optional `cursor`, and `page_size` (default 20,
maximum 50). It includes terminal messages only. Pages walk backward from the
most recent message while each returned page stays in chronological order. Its
decimal cursor means "before this ordinal"; ordinals are immutable, so walking
the cursor cannot skip or duplicate messages. Interrupted and failed messages
remain visible with their state. Each message body is capped at 16 KiB on a
UTF-8 boundary and reports `truncated: true` when shortened; the result also
reports the complete terminal-message count.

## Preconditions, history, and durability

Every mutation is checked against what was read, applied atomically, durable
before it answers, and bracketed in history.

- Read immediately before writing and send its opaque base revision.
- Operations whose placement or replacement depends on text also send the
  exact expected text.
- Validate a complete edit batch against a fork before changing the live
  document.
- Success is returned only after Store durability acknowledgement.
- MCP mutations capture paired `mcp_before` and `mcp_after` history markers
  sharing a boundary id.
- Restore is forward-moving: it creates new operations matching retained state
  rather than rewinding or replacing the live CRDT.
- **A client changes only what it can read.** `edit_document`,
  `extract_to_document` (its source and an existing `target_document_id`),
  `save_document_version`, `list_document_versions` and
  `restore_document_version` admit exactly the manifest kinds `read_document`
  opens — a page or a file's note. Any other kind is refused before anything is
  written, with `read_document`'s own `invalid_request` naming the field that
  carried it. `compare_document_versions` names history entries rather than a
  document, and those ids reach a client only through the tools above
  ([BACKLOG](../../docs/mcp/BACKLOG.md#consistency)).

`compare_document_versions` answers `changes` — added, removed, moved,
reordered, and modified nodes in the destination's preorder, removals last — and
`unchanged_nodes`, **a count** of the nodes the two versions share untouched.
The versions are identical when `changes` is empty; the count is there because
four changes across two hundred untouched blocks is a different document from
four across five.

Conflicts fail explicitly. The client reads again and replans; the bridge never
guesses which concurrent content to overwrite.

### A refused call writes nothing; a partial one says what landed

**Every check runs before the first write**: readability, `base_revision`,
`expected`, and the whole batch on a fork. A call refused by any of them has
written nothing, not even the workspace and document ids a document that lacks
them is given — those ride in the document's next real write.

A mutation then makes its writes, its **effects**, in a fixed order, and stops
at the first that does not land:

| Tool | Effects, in order |
| --- | --- |
| `edit_document` | `system` (the tags the batch creates, when it creates any), `document` |
| `create_document` | `document`, `manifest` (its entry in the workspace's list) |
| `extract_to_document`, new destination | `destination_seed`, `manifest`, `destination`, `source` |
| `extract_to_document`, existing destination | `destination`, `source` |

When the first effect is refused, the answer is the refusal's own error and
nothing was saved. When a later one is, the answer is `partially_saved`: its
`message` says what to do next, and `details` carry `operation_id` and
`effects: [{ effect, document_id, state }]`, every planned effect with its
`state` (`saved`, `not_saved`), plus the tool's recovery fields — for
`extract_to_document`, `created_document_id`, `target_document_id`,
`source_document_id`, `source_unchanged: true` and `recovery_required: true`.
A rollback is never claimed. `save_status_unknown`, with the same `details` and
an `unknown` state, means a write was sent and never confirmed: read the
documents listed before retrying. The hosted server's answers are the same
([hosted-tools-v1](../../contracts/hosted-tools-v1.md)).

The read-before-write rule applies to changing an existing document. Bulk
creation has no prior revision to read: its strict, ordered seed batch and
idempotency key provide the corresponding safety boundary.

## Crossing documents

Loro tree moves cannot cross Loro documents. A cross-document "move" is:

1. read a `Cutting` from the source;
2. create and durably plant a copy in the destination with fresh node ids; then
3. delete or replace the source in its own document.

Destination-first ordering prevents data loss. If the destination becomes
durable and the source step fails, the answer is `partially_saved`, with the
new document's id and `source_unchanged: true`
([above](#a-refused-call-writes-nothing-a-partial-one-says-what-landed)).
Duplication is recoverable; lost content is not. High-level tools such as `extract_to_document` own this
coordination rather than asking an LLM to assemble several low-level calls.

`extract_to_document` covers every form of the move: several subtrees at once
(`extra_source_node_ids`, replaced together by one trail pill at the first
node's slot), a destination that already exists (`target_document_id`, content
landing at its top), and a block to land first beneath (`under_node_id`, which
the trail pill then deep-links to). Exactly one of `new_document_title` and
`target_document_id` names the destination; the destination write is durable
before the source is touched, in every form. This is the same machinery the
app's own *Move to document…* uses.

## Extending the model through MCP

MCP is a projection and command adapter over the Koru model, not where a new
model concept begins. Add and test the semantic operation in `WorkspaceDoc`
first; then expose that operation in MCP. If the bridge has to manipulate a
Loro container, mark, anchor, storage row, or snapshot directly to implement a
feature, the model API is missing the operation that every other peer will also
need.

For a new block `Kind`, follow [`BLOCKS.md`](../../guide/contributing/BLOCKS.md) first, then make an
explicit MCP decision even if the answer is "read-only for now". Reads are
exhaustive: `document_json`/`node_json` must continue to describe every node a
workspace can contain. Writable body kinds are the deliberately smaller
`InsertKind` set. Never silently map an unknown or unsupported kind to
`paragraph`; return its real stable token on reads and reject an unsupported
write explicitly.

For a new mutation or object, use this sequence:

1. **Name the public meaning.** Identify stable public IDs, typed values, and
   the user intent. Keep Store ids distinct from `NodeId`, and keep `TreeID`,
   storage keys, Loro containers, anchors, marks, op ids, updates, and snapshots
   out of public inputs.
2. **Put semantics in the model.** Add a rollback-safe `WorkspaceDoc` method
   which validates the complete operation. MCP should call it rather than
   recreate its invariants.
3. **Choose the smallest public vocabulary.** Prefer another strict variant on
   `EditOperation` or `InlineValue` when it composes with the existing tools.
   Add a high-level tool only when it coordinates a semantic transaction, such
   as cross-document extraction, that an LLM should not assemble from several
   failure-prone calls.
4. **Separate existing-document and creation semantics.** A live edit needs a
   base revision and exact expected values. If the operation is also meaningful
   during creation, add the identical wire shape to `InitialOperation`, allow
   references only to the supplied root or earlier inserts, and delegate to the
   ordinary edit implementation. Do not add `move`, `remove`, or another
   operation to seeding merely because it exists for live documents.
5. **Keep the published list small and portable** (see
   [What `tools/list` publishes](#what-toolslist-publishes)). Every request and
   tagged variant uses `deny_unknown_fields`; operation/value enums use
   `#[schemars(inline)]`. What an agent needs from a field's doc comment —
   ordering, UTF-8 coordinates, preconditions, defaults, limits, retry
   behavior — goes, condensed, into the tool's `#[tool]` description, because
   the published schema carries no prose. Every tool publishes a human title
   and explicit MCP safety hints (`readOnlyHint` and `openWorldHint`, plus
   `destructiveHint` and `idempotentHint` on a tool that writes), and no
   `outputSchema`. A new tool adds a sample of each new operation to
   `every_operation_fits_the_published_input_schema` when it adds a tagged
   union, joins exactly one [toolset](#toolsets) (`toolsets.rs`), and keeps
   `each_toolset_is_within_its_budget` and
   `the_published_tool_list_is_compact_and_within_its_budget` green — raising
   a toolset's budget is a decision to record in that table, not a number to
   bump.
6. **Authorize, then resolve routes in the adapter.** The shared executor maps
   each tool to its required Koru scope and workspace target before Store is
   touched. `InlineContext` turns public references
   into routed Koru values. The Store client may carry opaque CRDT bytes only on
   a private adapter route; raw bytes never become an MCP input. Every backend
   call retains `RequestContext` tenant, principal, and scopes so Koru Cloud can
   implement the same contract without trusting a local-only assumption.
7. **Return the shared projection.** Mutation results are JSON objects. When a
   mutation creates or materially changes a document, prefer the same shape as
   `read_document` over a smaller one-off response; returned ids and revision
   should remove a read, not force one.
8. **Make failure actionable.** Reject unknown fields, stale ids, failed text
   preconditions, invalid UTF-8 boundaries, unsupported kinds, and reused
   idempotency keys with stable error codes and a concrete reread/retry remedy.
   Never turn a bad field into a successful no-op.
9. **Test every boundary.** Pin the generated JSON Schema (including no
   unresolved `$ref`), strict deserialization, model behavior, Unicode,
   ordering/concurrency cases, Store durability, idempotent replay where
   relevant, semantic read-back, and a real official-SDK stdio exchange.
10. **Move the contract with the code.** Update this document, `docs/developers/API.md`,
    the relevant model guide/ADR, and host-facing user guides in the same
    change. Name every public tool here: a test enforces that. Add a Store
    capability when an adapter depends on new Store support.

This file is itself the runtime `koru://docs/model` resource (installed as
`docs/mcp/README.md`), served as its table of contents and one section at a
time. Keep each `##` section's first sentence a summary of the section — the
contents list it — and each section under about 6k tokens: a test holds every
answer to that. Development servers read this source from disk on
every request, so this file is the
quickest way to teach a restarted model a new contract without embedding prose
in the binary.
Release packaging copies the same file beside the executable and fails if it is
missing. Do not maintain a second hard-coded version.

## The run endpoint

A delegated run (see the [delegation index](../../docs/features/delegate/README.md)) does
not get the desktop bridge. It gets its own MCP server at
`<gateway>/v1/runs/<RunId>/mcp`, served by the Koru API gateway, with
**six artifact tools and no document tool**: nothing at this endpoint reads,
creates or edits a document, lists a workspace, or searches documents. The
bridge above carries every local workspace under the person's own
authority; a run carries a grant set resolved for it, and the two are
different servers with different credentials (ADR-348).

**Transport.** Streamable HTTP, stateless, JSON responses — the shape
Codex's `mcp_servers.<name>.url` expects. One JSON-RPC 2.0 message per
`POST`, answered as `application/json`; a notification is `202` with no
body; there is no `Mcp-Session-Id`; `GET` and `DELETE` answer `405` with
`{ "code": "method_not_allowed" }`. `initialize`, `ping`, `tools/list` and
`tools/call` are served; any other method is JSON-RPC `-32601`. A message
over 64 KiB is refused: bytes are registered from files, never sent inline.

**Authority.** The bearer is the run's endpoint token, issued once per
attempt by the orchestrator through `POST /v1/artifacts/authorities`
([API.md](../../docs/developers/API.md#artifacts)) and resolved on **every**
message, `initialize` included, against the durable authority record in
`artifacts.db`. **How it reaches the provider is part of the contract**
(ADR-359): the delegated launch carries it as `DelegationLaunch.credential`,
and an adapter presents it to the provider through the provider's own
*environment*, never on its command line — argv is readable by every process
on the machine and an environment block is not. For Codex that is `-c
mcp_servers.koru_run.bearer_token_env_var='KORU_RUN_MCP_TOKEN'` with the
variable set on the child alone
([codex.md](../../docs/features/terminal/providers/codex.md)). A launch that carries no
bearer renders no bearer override, and every call at its endpoint is
`401 authority_unknown`. Nothing in a call says who is calling: the tools take no
run id, no actor and no workspace, every input rejects unknown fields, and
`produced_by`, the output link and the family's creator all come from the
record. A refusal is `401` with one of three codes — `authority_unknown`
(never issued, a gateway session bearer, or a token for another run at
this URL), `stale_generation` (an earlier attempt's token; the orchestrator
advanced the generation) or `authority_revoked` (the run's authority was
revoked). A revocation or a fresh attempt is a row the next call reads, so
a provider that outlives a crashed delegate worker keeps publishing, and a
restarted gateway answers the same token.

**Grants (D28).** The record carries a set of workspace ids, frozen for the
attempt: the delegating workspace by default, removable in the modal; an
empty set denies all workspace access. A family is reachable when its
workspace is granted **or the run itself created it**, so with no grant a
run can still `create` into its own workspace and read and extend what it
made, while `get`, `read`, `search`, `attach_to_run` and `create_version`
on anything else are `permission_denied`.

**The register path rule.** `create` and `create_version` take a `path`
under `<run-workspace>/.artifacts/<RunId>/` — relative to it, or absolute
and inside it. It is refused with a distinct code when it contains `..`
(`path_traversal`), passes through or is a symbolic link (`path_symlink`)
or a junction (`path_junction`), resolves outside the folder after
canonicalization (`path_outside_run_folder`), when the folder itself does
not exist (`run_folder_missing`), when nothing is there (`file_not_found`)
or it is not a regular file (`not_a_file`), when it cannot be read
(`file_unreadable`), and when its size or modification time changed
between the listing and the read (`file_changed`). The bytes are hashed,
filed in the target workspace's blob store, and registered with an id
derived from `(run, attempt, canonical relative path, hash)` — so the same
call again returns the same version with `retried: true`, and the same
path with new bytes is the next version of the same family. No refusal
names the path.

**The tools.** Inputs and outputs are `structuredContent` objects; a
failure is `{ "code", "message" }` (optionally `details`) under `isError`,
never a JSON-RPC error, so the model can read the code. Ids are the
canonical v4 UUID strings of [API.md](../../docs/developers/API.md#artifacts).

| Tool | Input | Output |
| --- | --- | --- |
| `create` | `{ path, title, mime? }` — a new family in the run's workspace, titled `title`; `mime` is `type/subtype`, `application/octet-stream` when absent | `{ version, family, retried }` |
| `create_version` | `{ family, path, mime? }` — the next version of a reachable family, derived from its latest; `mime` defaults to the latest version's | `{ version, family, retried }` |
| `get` | `{ version }` | `{ version, family }` |
| `read` | `{ version }` | `{ version, mime, size_bytes, encoding: "utf8" \| "base64", content }` up to 1 MiB; above it `{ version, mime, size_bytes, reason: "content_too_large", bound_bytes }` and no bytes |
| `search` | `{ query }` — families in the granted workspaces whose title contains `query`, case-insensitive; empty matches all | `{ hits: [{ family, versions }], truncated }`, at most 50 families |
| `attach_to_run` | `{ version }` — record the version as this run's input | `{ link }` |

Failure codes beyond the path rule are the artifact store's
(`artifact_family_not_found`, `artifact_not_found`,
`artifact_family_retired`, `registration_conflict`, `permission_denied`,
`invalid_request`, `artifact_storage_failed`, `artifacts_unavailable`),
plus `unknown_tool` for a name outside the six.

**Not here, by design.** No document-editing tool; no `list_workspaces`;
no provider-native child sessions (§7.3 flags and terminates them); no
callback from the gateway to the run. The instructions the model reads
first are P1.12's preamble, which names `.artifacts/<RunId>/` and these six
tools exactly. `KORU_RUN_MCP_DEBUG` prints one line per call — the tool,
the code, the elapsed time; never an argument, a path or a title.

## Views

`show_document` shows a person one document in an interactive view inside the
conversation, where they can read it, edit it and save. It is for a host that
renders MCP Apps (the `io.modelcontextprotocol/ui` extension); an agent that
wants a document's content calls `read_document`, as before.

**When to call it.** When the person asks to see, open or show a note, a
document or a task list. It takes `workspace_id` and `document_id`, the
arguments of `read_document`, and needs the same access. Do not call it to
read: it puts a view in front of the person each time.

**What it answers.** The structured result is `read_document`'s, with the
`workspace_id` the call named, and is what the view draws from. The text
block is one sentence that names the document and says the person may change
it, not the document: a model is told what is on screen without being handed
content it did not ask for. Because the person can edit in the view, read the
document again before quoting or changing it. After a save the view tells the
host what changed, in one sentence, for the model's next turn.

**What the view does.** It is one self-contained HTML document, served as the
resource `show_document` names in `_meta.ui.resourceUri`
(`ui://koru/document-<revision>.html`, MIME `text/html;profile=mcp-app`). It
loads nothing from the network and asks for no permission. It shows the
title, headings, paragraphs, quotes, lists, checklists, tasks and images, with
their formatting; code, tables and files are shown and not editable, and an
image can be looked at and not changed. A person can change a block's text
and the title, tick a checkbox or a task, add a block with Enter and remove
an empty one with Backspace. A block that holds a link or a reference to
another document is read-only, because its text carries the link's anchor; a
document reference opens that document in the view.

**What its resource declares depends on who reads it**
(`apps::ViewDeclaration`). Every host is sent `_meta.ui: { prefersBorder:
true }` and nothing more: no `domain`, no `csp`, no `permissions`, so the
host's default policy, no network at all, is the one the view runs under.
Claude reads `_meta.ui.domain` only for a view that runs its own OAuth flow,
and then as a hash of the connector's URL, so a domain it did not compute is
not one to send it. **ChatGPT is the exception**: its app directory requires
an app with a view to declare `domain`, as the app's own origin, and a `csp`
listing exactly what the view loads. So the hosted server, when the
connection's OAuth client is ChatGPT's (`https://chatgpt.com/oauth/client.json`),
sends `domain: "https://www.koru.do"` and a `csp` whose `connectDomains`,
`resourceDomains` and `frameDomains` are all empty: the same no-network
policy, written out. The view opens no koru.do page of its own; a link in a
document is opened through the host's `ui/open-link`. The local bridge
always sends the first form. The HTML is the same either way.

**Formatting.** The view draws the marks a read reports in `runs` and a
block's `metadata.align` (`center` and `end`; `start` is the default). A
person puts bold, italic, underline or strikethrough on a selection in one
block with Koru's own chords (Ctrl+B, Ctrl+I, Ctrl+U, Ctrl+Shift+S) or the
four buttons, and takes it off the same way when all of the selection has
it. It is saved with `set_mark`. A block whose text did not change sends
only the ranges that differ. One whose text did change is sent every mark it
has or had, on and off over the whole line, after its `replace_text`: where
a typed character falls relative to a mark is what the person saw on the
page, not something left to how the text was merged. `code`, highlights,
links and alignment are drawn and kept, and are not set from the view.

**Lists.** A list is a `listblock` whose children are its items, and the
view draws every list style a read reports. `- ` or `* ` typed at the start
of a paragraph makes the paragraph a bullet: an item of the bullet list just
above it when there is one, of a new list otherwise. Enter in an item adds
the next item; Enter or Backspace in the last item, when it is empty, makes
it a paragraph after the list, and a list left with no item is removed. A
new list is always a bullet list, because no `edit_document` operation sets
a list's style: a list inserted without one is drawn as bullets everywhere.

**Images.** A view may load nothing from the network, so an image reaches it
as the answer to a tool call. `read_image` takes `workspace_id`,
`document_id` and the `node_id` of an image block, and answers the image as
an MCP image content block, with `{ node_id, mime, width, height }` as its
structured content. An image of at most 256 KiB that is a PNG, JPEG, GIF or
WebP is answered as it is stored. Anything else is scaled to fit 1,280
pixels on its longer edge and encoded again, as PNG when it has transparency
and JPEG when it has none, and the answer's `mime`, `width` and `height` are
those of what was sent. A node that is not an image block is
`invalid_request`, one that is not in the document `stale_node`, and bytes
that do not decode `image_not_previewable`. The tool is published for the
view alone (`_meta.ui.visibility: ["app"]`), so a host that renders views
does not offer it to the model. **A hosted server serves it too**, wherever
it serves `read_document`, by fetching the bytes from Koru Cloud under the
connection's own access: there an image stored larger than 8 MiB is refused
`image_too_large` before it is fetched, and two images are read at a time.
Where an image cannot be read the view shows its name in its place.

**It hears of a change by keeping one call open.** The extension gives a
view no notification that its data moved, and this contract is ask and
answer. So the view calls `watch_document` with `workspace_id`,
`document_id` and the `revision` it holds, and the bridge answers
`{ changed: true, revision }` as soon as the document is at another
revision, or `{ changed: false, revision }` after 25 seconds, and the view
asks again. An edit an assistant makes in the same conversation, or a person
makes in Koru, is on the page a moment later (measured: 69 ms after the edit
was saved). The call waits in the Store's room for the document, on a thread
of its own, so the calls made meanwhile are answered beside it. A revision
the document has already left is answered at once. With unsaved edits on the
page the view does not redraw; it asks again when they are saved. The view
does not watch while its page is hidden. **Local bridges only**: a hosted
server does not list the tool and refuses it `tool_not_available`, as does
any host with no room to wait in.

**It also reads when it opens and when the person comes back.** What a host
hands a view is the answer to the call that opened it, which a conversation
opened again serves from what it kept, so the view reads the document once
as it opens. Where there is no watch, it reads again when it regains focus
or the pointer comes to it, with nothing unsaved and no read in the last
four seconds, and draws the document again if the revision moved.

**It saves with `edit_document`, and reads with `read_document`.** The view
calls those two tools through the host, under the connection's own access, so
a save is the batch an agent would send: `replace_text`, `set_mark`,
`set_done`, `insert` with local names, `move` into or out of a list, and
`remove`, each with the block's text as `expected`.
Nothing about saving is particular to the view:

- A block that changed somewhere else since the view read it is refused
  `precondition_failed`, as for any caller. The view reads the document
  again, keeps what the person typed, shows what the block now says, and
  sends nothing for that block until the person chooses one of the two.
- A connection that may only read is shown the document and refused the save.
- On a hosted server, a save that answers `save_status_unknown`,
  `edit_not_saved` or `partially_saved` makes the view read the document
  again rather than send the batch a second time.

**It is `read_document` below the surface.** `show_document` is not a tool
of the executor: the bridge and the hosted server list it beside the catalog
and run it as `read_document`, so capabilities, scope, workspace access and a
hosted document's `claim` are that tool's. It is listed with the `docs`
toolset, and is not in the catalog Koru AI reads, because Koru AI renders no
views. `read_image` is a tool of the executor, because it reads a blob, but
is in no router and no catalog either; a host serves it wherever it serves
`read_document`, and both are listed with the `docs` toolset. A host without the extension ignores `_meta.ui` and can still call
`show_document`; the text says to use `read_document`.

The three add 1,583 bytes to `tools/list` (`show_document` 645,
`read_image` 459, `watch_document` 476, a separator each), under a budget
line of their own ([Toolsets](#toolsets)). Every agent reads them, including
one that renders no view.

`scripts/dev/mcp-app-host.html` is a stand-in host for working on the view in
a browser, with a document held in the page.

## Future MCP improvements

What this surface does not do yet, and what being without it costs, is
[BACKLOG.md](../../docs/mcp/BACKLOG.md) — one place, so a follow-up is not recorded twice and
half-fixed once.

## Local and cloud hosting

Local desktop hosts launch `koru-mcp serve --stdio` as their child process. Koru
Store is the persistent service; the stdio bridge is not a separately managed
daemon. A future Koru Cloud host will supply remote transport, tenant,
authenticated principal, and scopes through the existing backend context. Tool
schemas and document semantics remain the same.

A hosted call through an app connection differs in three places
([hosted-tools-v1](../../contracts/hosted-tools-v1.md)): its answers carry no
`history` (history is a device's), `create_document` always answers its
`idempotency_key`, and every change it makes carries an `actor/1` commit
message naming the connection
([connector-attribution-v1](../../contracts/connector-attribution-v1.md)). Local
changes carry no message.

## Trusted native page operations

The embedded native owner prepares shared Create/Edit requests through
`LocalBackend::prepare_native_write` before acquiring its effect lease. The
opaque prepared request exposes only a normalized description/fingerprint and
cannot be replaced at execution. Native creation is a root page; the owner,
never provider arguments, supplies its persisted candidate and scoped Store key.
Page-body text, structure and formatting use the same semantic operation engine.
Inline references, attributes/tags, task completion/task insertion, images and
other secondary effects refuse explicitly before writes. Ordinary MCP vocabulary
and behavior remain unchanged.

Exact local edits compare decoded VV both at semantic preparation and under the
sole Store owner. Complete-causality preview rejects Loro successful-but-pending
imports before live mutation. A successful Store flush plus pinned exact version
returns evidence to the delegate; this module never announces Run Saved itself.
Uncertain edit outcomes stay Unconfirmed, with no content-based inference or
blind replay. Creation reconciliation uses immutable Store origin and a current
published page, then idempotently pins only its original state; it never repairs
page bytes or missing placement. Current authorization and effect/drain ordering
remain the caller's responsibility. These embedded methods do not fall back to
ordinary Store HTTP or a broad Chat tool bridge when unavailable.

The native catalog derives these four shared definitions and advertises only
supported fields and operations. Its operation identity is added by the trusted
transport, while candidate and Store key never come from provider arguments.
Requests are counted through a bounded serializer before fingerprint allocation.
A semantic no-change is a refusal, not Saved.

Effect calls return typed Refused or Unconfirmed outcomes: current-authority,
visibility and exact-revision refusal proven before mutation does not hold an
unknown effect. Once a seed or edit may have started, lost replies and later
evidence failures stay Unconfirmed. Callers must not infer phase from error
strings. An edit with unknown outcome is not automatically replayable or drainable.
The current implementation retains its effect until independent proof exists.

Target metadata comes from the current live Manifest, including a bounded
ancestor Trash check. A stale SQLite listing projection is never visibility
authority; missing projection data refuses availability. Current authorization
must be checked again under the same Store lock as the effect. No workspace-wide
listing is needed for this targeted validation.

## Native Bot tools

Bot conversations run in the native engine. Their provider tools are bound to
an authenticated worker, turn generation, Bot and conversation at arrival;
provider arguments cannot substitute another caller. All Bot-domain tool
declarations live in [`bot_tools.rs`](src/bot_tools.rs) alongside the shared
registry in [`registry.rs`](src/registry.rs) and are delivered to Bots in one
complete catalog over workspace IPC (`bots_workspace.rs`). Arguments are closed;
unknown fields are refused.

### Global Bot reads

The agent receives a tool list at launch. A call also needs current
permission for the task. An ordinary Bot sees its own workspace. A global
Bot on a limited task can only use that workspace. On a profile-wide task
it may read the person's active Bots across workspaces in the same profile.

- `list_waiting_cards` is exclusive to native global Bots on profile-wide
  tasks. Start with `{}`. The result contains `cards` in queue order and
  `next`. Each card has its `address` and `item`. A shared room or a Bot
  available in several workspaces does not repeat a card. Pass the string
  in `next` as `cursor` in the same task, stopping at null. Start over if
  the queue or membership changes. This read cannot answer or clear cards.
- For `read_bot_memory`, `list_seen`, `list_routines`, `list_conversations`
  and `read_conversation`, omit `bot_id` to select yourself. Selecting
  another Bot requires profile reach. `read_bot_memory` returns the selected
  `bot_id`, its `memory_page` (null when unbound) and `seen_lists`. Loss of
  access returns an error. These selectors never apply to writes.
- Removing global access refuses the next call even if the agent still
  displays the old catalog. The next task starts with the ordinary catalog.

### Global Bot writes

A native Bot needs a task with profile reach for these additional tools
and for the full page editor. Each call checks current access and the target
workspace's placement. Ordinary and limited tasks retain the narrower
page editor.

- Native `create_document`, `edit_document`, `add_image`, `replace_image`,
  `restore_document_version`, `save_document_version` and `ensure_file_note`
  require a UUID v4 `operation_id`. Include the current `base_revision` for
  edits, image changes and restores. Saving a manual version and ensuring
  a file note use current state and take no revision.
- A wide `create_document` may specify `parent_document_id`. Its
  `initial_operations` may also use `add_tag` and `remove_tag` on a seeded
  node. These two initial operations are specific to this Bot editor.
  Both page tools resolve all tags in the target workspace before recording
  a request. A missing tag returns `tag_not_found` with `details.tag` and
  leaves the operation id free. Make the tag separately before retrying.
  Ordinary and limited tasks cannot use tag operations.
- `create_image_upload` issues a temporary grant for this Bot, conversation
  and workspace. Follow the upload's PUT instructions before passing its
  `upload_id` to a page operation. An insertion returns a derived `node_id`.
  Replacing an image needs an existing block and returns `already_so: true`
  for an exact match.
- Use `list_document_versions` and `compare_document_versions` to inspect
  history. A manual save appends a unique mark to the label and returns
  `entry_id`. A restore takes an entry from that same page.
- `ensure_file_note` returns `note_id` and `created`. An existing note or
  a matching image produces no new page output.
- A retry in the same conversation must use exactly the original arguments
  and id. A pending attempt is never repeated. A confirmed result is retained.
  `present: false` means the page or image is gone. `presence: "could_not_check"`
  means current access or state could not be verified. An unresolved request
  waits for a person and stays closed even after Continue. Read the page again
  before asking for a new change under a fresh id.
- `create_bot` uses `idempotency_key`. A repeat returns the first Bot id
  even if that Bot has since been deleted. The created Bot has Default
  access in its own workspace. This call cannot make a Bot global.

### Publish a generated file or image

Use `publish_artifact` from a Bot turn to keep a small file with the
conversation. The gateway derives the destination from the authenticated
turn. Supply a fresh UUID in `request_id`, a `file_name` with its extension,
the matching `mime_type` and standard base64 in `bytes`. For example, this
publishes a CSV with one column and one value.

```json
{
  "request_id": "a11a326d-60ff-4dd1-8d2b-acc0eaae600e",
  "file_name": "answer.csv",
  "mime_type": "text/csv",
  "bytes": "YW5zd2VyCjQyCg=="
}
```

The complete encoded tool call must fit within 1 MiB. The regular file
and image checks also apply. Wait for the returned `artifact_id` and
`attachment_id` before reporting success. To recover a lost response,
use the original request ID and identical input. Generate a new ID for
a different result. The tool accepts file contents only. Local paths
cannot supply a file or select a destination.

### Memory and seen lists

Role, Knowledge and Memory are ordinary workspace pages in the Bot's Library.
Memory is selected or cleared in the Bot's Library using the existing page
picker; its page opens in the ordinary editor. Binding or clearing Memory is an
exact-revision, idempotent native change that preserves the current Role and
Knowledge, including retries. Reading and editing pages uses the shared native
workspace operations and their current authority. Because the person opens
Memory and Bot state/playbook pages in Koru's editor to review and amend them,
keep their content cleanly structured with headings, short sections, and bullet
lists rather than dense walls of plain text.

Seen lists track items a Bot's Routines have already reported (handles, post
ids, links) so overlapping runs never report the same item twice. Keep durable
facts in Memory, not in seen lists.

| Tool | Arguments | Result and behavior |
| --- | --- | --- |
| `mark_seen` | `{ id, list, items }` | Atomically records items in `list` and returns `{ list, already_seen, new }`, reporting only items not already present. Up to 100 items of up to 200 characters per call; each list keeps the newest 2,000 items, at most 32 lists per Bot, list names up to 64 characters. |
| `list_seen` | `{ bot_id?, list?, prefix?, after? }` | Without `list`: seen-list summaries. With `list`: items in lexicographic order, optionally filtered by literal `prefix`; pass `next` as `after` for another page. See [Global Bot reads](#global-bot-reads) for `bot_id`. |
| `forget_seen` | `{ id, list, items }` | Removes items from `list` so they count as new again. Reuse `id` and identical arguments after uncertainty. |

### Conversation history, collaboration and terminals

| Tool | Arguments | Result and behavior |
| --- | --- | --- |
| `read_older_messages` | `{ after? }`, a nonnegative sequence, default `0` | `{ messages }`, an ordered page from the bound conversation. Use the last sequence as `after` to continue. |
| `handoff_in_room` | `{ request_id, to, body, follow_up? }` | Bot only. Queue a nonempty message for a different current Room participant. An optional follow-up task returns the answer to the sender in that Room. |
| `suggest_participant` | `{ request_id, to }` | Bot only. Ask the person to add a workspace Bot to this conversation. The suggestion grants no access. |
| `list_bots` | `{ workspace_id?, after? }`, UUIDs or `null` | Up to 64 other active Bots and `next`. With profile reach each includes its home `workspace_id`, and an optional workspace selects that home. Otherwise only the task's workspace is available. Discovery grants no permission to send. External Person calls require `workspace_id`, return `team_paused` and include `paused`, `lifecycle` and `main_thread` for each Bot. |
| `message_bot` | `{ id, to, source_message, body, thread?, deadline_ms? }` (Bot) / `{ id, to, body, thread?, deadline_ms? }` (Person) | `{ status: "accepted", message, thread, sequence }`, a durable message receipt. Required identities are UUIDs; `body` is nonempty. Omit `thread` to open a side conversation (Bot) or target `main_thread` (Person); if supplied it must be the caller's own active conversation. Messages sent from an outside MCP client carry an `external_sender` attribution derived from the client's MCP `clientInfo.name` and any `--client-name` flag. |
| `list_conversations` | `{ bot_id?, before? }` | Active conversations, newest activity first for Bots (omitting the current thread, cursor `{ at_ms, id }`) or main-first for Persons (cursor `{ main, updated_at_ms, thread }`). Each entry carries id, kind, title, other Bots, Routine name, message count, and last activity time. Pass `next` as `before` for an older page. |
| `read_conversation` | `{ bot_id?, conversation, after? }` | Ordered page of messages in a conversation the Bot participates in, each labelled with who sent it. Pass `next` as `after` for another page. Reading changes nothing there; answer the person in the current conversation. |
| `open_terminal` | `{ directory, program? }` | Opens a terminal tab in an absolute folder on this computer in the person's Koru window (`platform-shell` for Command Prompt on Windows, `powershell`, `bash` for Git Bash, or agent CLIs `claude`, `codex-cli`, `opencode`, `grok`, `kimi`, `copilot`, `qwen`, `antigravity`, `muse`, `devin`). You cannot type into it; tell the person what to run. Opens automatically only in conversations the person is in (`main`, `conversation`, `branch`); elsewhere returns a `koru-terminal:` Markdown link for them to click. |

In an assignment or Room, a Bot cannot use `message_bot` to bring in
another Bot. Use `list_bots` to find workspace Bot IDs. In a Room,
`room_member: true` identifies a current participant. Use that ID
in `to` for a handoff. For someone outside the Room, suggest the
participant and wait for the person to add them. Both tools take a
fresh UUID in `request_id`. Retry with identical arguments and the
same UUID if the response is lost. A successful handoff records the
request. End your turn to let the next participant respond.

For `message_bot`, `source_message` must identify work offered to the current Bot turn. Current
collaboration access, the caller's *May ask other bots* setting, and bounded
conversation accounting are checked by the engine. Reuse `id` and identical
arguments after an uncertain reply. Acceptance does not mean the recipient has
answered.

`message_bot` returns without waiting. A side conversation's answer continues
the originating conversation; the UI groups actual delivery and reply receipts
under the originating turn and can show the exact returned message. Tell the
person briefly whom you are asking and why before calling, then give one short
confirmation for the group of accepted requests. When replies arrive, answer
the person's original question using their actual contents and say which
replies are still outstanding. Never claim a Bot replied without a received
message, and do not repeat the UI's delivery/progress status lines.

A person's `@Bot` mention carries a structured Bot identity. The engine checks
collaboration access and routes that message to the named participants; it does
not append an instruction to invoke a retired ask tool. Opening a side
conversation is observation and does not itself join it or start work.

### Routines

A recurrence is `{ type: "floating", cron }` (device local time) or
`{ type: "zoned", cron, zone }` (explicit IANA time zone).

Koru uses a five-field cron dialect — `minute hour day-of-month month day-of-week` — with `month` always `*`:

- **Hourly:** `M * * * *`, `*/N * * * *`, or `M1,M2 * * * *`
- **Daily:** `M H * * *`, every `N` hours `M */N * * *` (`N` in `2, 3, 4, 6, 8, 12`), or several hours `M H1,H2 * * *`
- **Weekly:** `M H * * DAYS`, where `DAYS` are names `MON..SUN` or standard numbers `0-7` (`0` and `7` are Sunday), as a list (`MON,WED,FRI` or `1,3,5`) or one range (`MON-FRI` or `1-5`)
- **Monthly:** `M H D * *`

Do not combine day-of-month and weekdays; seconds, `@macros`, and other step
forms are unsupported. `invalid_schedule` means the cron expression or IANA
zone broke one of these rules, and its message names the rule.

| Tool | Arguments | Result and behavior |
| --- | --- | --- |
| `list_routines` | `{ bot_id?, after? }`, UUIDs or `null` | `{ bot_revision, items, next }`, with exact definition revisions, timing, on/off state, and model/effort (absent: agent default). |
| `create_routine` | `{ id, expected_bot_revision, name, objective, recurrence, model?, effort? }` | `{ routine }`. Creates an enabled Routine for the bound Bot with default narrow access. Read `expected_bot_revision` from `list_routines`. |
| `edit_routine` | `{ id, routine, revision, name, objective, recurrence, model?, effort? }` | `{ routine }`. Changes the definition under its exact revision, preserving on/off state and the separate access grant. |
| `delete_routine` | `{ id, routine, revision }` | Permanently removes the Routine at its exact revision (confirm with the person unless named). In-flight runs and past results/cards remain. |
| `run_routine` | `{ id, routine, revision }` | The durable queued or skipped occurrence receipt, not a completed result. Keeps the existing on/off setting and access. |
| `set_routine_attention` | `{ id, occurrence, needs_person }` | Declares before finishing a Routine run whether the person needs to review or act on it (`false` hides the review card for purely informational or no-change runs; omission shows a card conservatively). Still finish with your result text. |
| `read_routine_result` | `{ occurrence, offset? }` | Reads the full retained Routine result attached to a person's message using `routine_context.occurrence`; pass `next` as `offset` until complete. |
| `show_card` | `{ id, occurrence, card }` | Shows the Routine result as a review card (`title` 1–200 chars, optional `body` ≤2,000 chars Markdown, up to 4 `documents` with label/detail ≤60 chars, optional `draft` ≤4,000 chars editable by default, up to 3 `actions` with at most one `primary`; *Not now* is always supplied). A card always needs the person. When the person presses an action, you receive `'label [id]'` followed by the draft as they left it; do no proposed work before that press. `invalid_card` means a bound was exceeded. |
| `clear_routine_reviews` | `{ id, routine? }` | `{ cleared, routine }`. Marks your pending Routine review cards read/cleared — all Routines when `routine` is omitted or `null`, or one Routine by UUID from `list_routines`. Open questions and failed starts stay in the queue. |

Mutation identities are UUIDs and revisions are positive integers. Reuse the
same `id` and exact arguments after uncertainty. Providers cannot choose another
Bot, owner, working folder or access grant. Optional `model` names one of the
agent's models (or `default`) and `effort` picks a reasoning level (`default`,
`off`, `on`, `minimal`, `low`, `medium`, `high`, `xhigh`, `max`); omitting
either leaves the agent's default (or current value on edit). New Routines start on; later pause/enable and access changes are the person's
controls. A Routine's `objective` opens in **Edit routine** as an editable
Markdown note, so format it in clean Markdown (short `##` headings, bullet lists
for steps, rules, and constraints, inline code for IDs/tool names, and short
paragraphs with blank lines — never one wall of text) so the person can read and
amend it easily. Explain the task and timing so the person can review them. Do
not broaden access or restart an existing paused Routine through another tool.

Queued Routine work waits for capacity. Acknowledge its actual receipt and
finish the main turn; do not perform the Routine objective there or poll while
holding capacity. Results appear in the Routine's existing conversation and
occurrence cards. Ordinary delegated Runs retain their separate artifact tools
and result semantics described above.
