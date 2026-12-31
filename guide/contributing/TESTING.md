# Test architecture

Directory-root registry, scope, path-codec and editor-boundary tests are pure
and run with the normal suite. Physical filesystem and real-font evidence use
opt-in probes, outside `cargo test`:

- Build `cargo build -p koru-api-gateway --example directory_roots_probe`, then
  run `powershell -NoProfile -ExecutionPolicy Bypass -File scripts/dev/directory-roots-acceptance.ps1 -Action Probe`.
  The harness creates and retains a fresh tree below
  `target/directory-roots-acceptance`, including Windows junction fixtures and
  JSON evidence. It refuses reused fixture roots and writes outside that tree.
- `cargo run -p koru-ui --example notepad_probe -- --check-only` checks real-font
  CRLF geometry, byte selections, IME, undo and long-token wrapping. Without
  `--check-only`, it also reports editor latency. Fetch the pinned fonts first;
  timings during other builds are diagnostic, not an idle release measurement.
- Build `cargo build -p koru-api-gateway --example directory_save_probe`, then
  run `powershell -NoProfile -ExecutionPolicy Bypass -File scripts/dev/directory-roots-acceptance.ps1 -Action SaveProbe`.
  It exercises guarded replacement, exclusive copy, conflicts, read-only and
  long paths, with subprocess exits before and after publication. Both byte
  versions and evidence remain in disposable fixtures. This proves recovery
  after process exit; it does not establish power-loss durability or a
  cross-process compare-and-swap.

Starting the isolated desktop from the harness records a pending observation,
not a passing GUI journey. No probe copies real profiles or changes installed
PATH, Explorer registration, or firewall permissions.

`cargo run -p koru-api-gateway --example directory_index_probe -- --isolated-fixture`
checks background text reads against fresh retained fixtures under
`target/directory-index-probes`. It covers the independent 5 MiB indexing
budget, UTF-8/BOM preservation, extensionless names, binary name-only behavior,
changed ignore rules and metadata, and refused link traversal. Its JSON receipt
reports read timings, not whole-index throughput. It does not create cloud
placeholders or change provider configuration; no-hydration behavior still needs
real-provider acceptance. Worker and index tests use fake filesystems and
in-memory SQLite only.

Reparse-classifier tests distinguish the sixteen documented Cloud Files tags
from name-surrogate links and unknown tags for both files and folders. A
recognized Cloud tag does not override offline/recall availability checks.
These pure tests do not establish real-provider hydration behavior. Native
read probes retain ordinary-file and symlink cases; they never create synthetic
cloud placeholders or manipulate provider state.

For the full local-search HTTP journey, build
`cargo build -p koru-api-gateway --example directory_search_gateway_probe`, then
run `powershell -NoProfile -ExecutionPolicy Bypass -File scripts/dev/directory-roots-acceptance.ps1 -Action SearchProbe`.
The retained fixture covers permission denial, native search/history isolation,
body budgets, ignore changes, a 10,000-file scan, concurrent queries, removal
during scanning and rebuilding an empty cache. Reported query/scan timings do
not establish desktop typing or real-provider acceptance.

Windows installation integration has a separate opt-in native probe:
`cargo run -p koru-url-scheme --example directory_integration_probe -- --isolated-fixture`.
It remaps every key into a fresh retained `HKCU\Software\Koru\IntegrationProbes`
subtree. It never updates the real PATH or Explorer handlers, broadcasts a
change, or launches an application. Ordinary integration tests use an in-memory
registry and the OS's in-memory argument parser; installer/tray interaction
still needs explicit physical acceptance.

`cargo run -p koru-api-gateway --example directory_handle_rename_probe -- --isolated-fixture`
creates a fresh retained tree below `target/directory-handle-rename-probes`.
It exercises Windows handle renames, pinned-stage copying, ACL/attribute and
alternate-stream behavior, followed by the real adapter's metadata-preserving
save. It also demonstrates why the default-stream lock is not an all-stream
lock and why the original recovery artifact is retained after successful saves.

The Bots engine foundation has in-memory schema/diagnostic tests in
`crates/koru-bots-engine/src/database/tests.rs`. Its process proof is opt-in:
`cargo test -p koru-bots-engine --test engine_process -- --run --root <new-absolute-directory>`.
It uses the production supervisor and worker composition on disposable data;
ordinary suite invocation skips it. The Windows `bots_containment` integration
test in `koru-agent-worker` uses the production supervisor and provider launcher
with a stand-in provider, and proves descendant death plus ancestor survival
after killing each supervisor in a fresh five-process chain.

`cargo test -p koru-bots-engine --test bot_process -- --run --root <new-absolute-directory>`
proves the actual Windows engine/launcher/Bot worker registration and idle
lifetime, registration timeout, wake during shutdown, and nested containment
with a scripted provider. It opens new engine.db and bot.db files only under
that fresh root. No Store or account is used; ordinary suite invocation skips it.

The Bots session driver's ordinary tests use in-memory databases and scripted
providers. Its separate Windows proof is opt-in:
`python crates/koru-bots-engine/tests/session_process.py --run --root <new-absolute-directory> --program <installed-ACP-wrapper>`.
Use the qualified wrapper named by the Bots provider matrix and the roadmap's
bounded build environment. The driver starts an empty synthetic MCP endpoint,
then runs the `session_process` Cargo target in an owned kill-on-close job.
It sends synthetic content through two real provider processes and checks
persisted resume, exact input evidence and replacement MCP authentication.
It uses the provider's existing signed-in account, with built-in tools and
inherited settings/MCP configuration disabled. No Store or real page is opened.
Normal Cargo invocation of that target skips before any I/O. This proves the
session library and its planned-port fixture, not production Bot admission,
the tool door, native writes or the UI.

A rejected account repair can preserve the stored credential and immediately
restore it into a fresh held context, whose legitimate refresh changes those
bytes. The switching fixture holds that account's existing inspection gate while
checking cleanup's exact byte equality, then releases it and verifies restored
sign-in. Receiving the repair result fences its cleanup, not later background
restoration; sleeps or relaxed token comparisons do not establish that boundary.

Warm-query counter tests wait for the projector's `pending == 0` and
`sweeping == false` before taking their baseline, and refuse a failed
projection. A sweep can make task rows visible while a commit is still in the
debounce queue; seeing the expected rows does not mean fixture work is idle.
The queries must still leave the document-walk counter unchanged.

MCP revision assertions compare decoded Loro version vectors. Equal vectors
can encode their entries in different orders; malformed evidence must fail,
and a different causal vector must remain different. This does not replace
exact-byte assertions where stored bytes or their hashes are the contract.

The provider catalog serves background model listings before persisting its
cache. Persistence assertions must wait for the expected stored value with a
bounded deadline; a successful `serve` or a write count is not a save barrier.
Version invalidation can write an empty catalog before the refreshed entry.

The workspace host's native-menu queue tests share `QUEUE_TEST_LOCK` across
each ingest/drain sequence. Distinct fixture ids do not isolate the tests:
the production drain consumes every queued id, including another test's.

The opt-in Windows `directory_mutations_probe` gateway example creates and
retains fresh fixtures below `target/directory-mutations-probes`. Run it with
`--isolated-fixture` after building the example. It checks exclusive empty-file
and folder creation, identity-bound same-folder rename, canonical rename
receipts, collisions, ignore changes and ambiguous outcomes. Its subprocess
exits check retained namespace outcomes, not power-loss durability. It neither
recycles items nor cleans up fixtures. The corresponding unit tests check path
receipt boundaries entirely in memory. Real-provider and GUI acceptance remain
separate from these ordinary local-filesystem checks.

The schedule SSE drop regression holds its fake bridge open with a channel
until `Drop` returns, proving cancellation does not join the bridge. It does
not measure a 100 ms wall-clock deadline: the former fake held the cancellation
mutex through a 250 ms sleep, so reading the cancelled flag could itself exceed
the deadline after a correct, immediate drop.

Mobile Run compatibility fixtures use `RUN_DOCUMENT_SCHEMA_VERSION + 1` for
a newer document. A literal `2` became a supported document when scheduled Run
provenance raised the current version, leaving the fixture testing the opposite
of its stated newer-build case.

Where the suite lives and what each part covers.

`koru-sqlite`'s four file-backed tests and `koru-free-space`'s three volume
tests are ignored by default: they create temporary files and query the host's
filesystem. They still compile in ordinary workspace tests; SQLite's two
in-memory migration tests still run. Run the physical checks explicitly with
`cargo test -p koru-sqlite -p koru-free-space -- --ignored`. Each owns a fresh
temporary directory. Reading back SQLite pragmas proves configuration, not
survival of a power cut; free-space results exercise only the host platform.
The missing-path fixture has platform-specific expectations: Windows'
[volume-path resolution](https://learn.microsoft.com/en-us/windows/win32/api/fileapi/nf-fileapi-getvolumepathnamew)
accepts a missing final component on an existing volume, while Unix refuses
the missing path. A free-space query must not double as an existence check.

The hosted Cloud service's own tests — its PostgreSQL, disk, worker and
publication fixtures — live with that service and are not in this
repository. What is here covers the client and shared halves.

Cloud record duplex tests (`crates/koru-network-iroh/src/cloud/`) use bounded memory streams and output buffers. They
cover crossed large records, event-wait cancellation after partial I/O, retained
receipt ownership, EOF/explicit cancellation, and absolute deadlines. Two
regressions reproduce ready I/O winning after expiry; the wrapper now checks
expiry first. These prove transport ownership, not worker activation.

Cloud admission preparation tests use memory streams to check verified input,
unchanged whole-handshake deadlines, retained-context disposal, credential
expiry during preparation, and immediate scoped fencing during an idle finish.

Cloud worker endpoint tests use actual loopback UDP and the existing in-process
HTTP relay. They exercise fixed binding, configured advertisement, signed
Profile/Workspace admission and replacement streams, endpoint teardown/rebind,
and a relay-only client with no UDP transport. Current authorization remains an
explicit fixture and document transfer remains gated. These tests touch no disk,
Store, public relay, provider or telemetry.

The disconnected Plan 20 object candidate's tests live beside
`koru-replication/src/cloud/object` and its codec/identity/causal modules. They
consume raw pinned object/Loro fixtures, independent expected metadata and
real in-memory model readers. Actual malformed encodings, pending ancestors,
checkpoint mode, external legacy document identity and Profile scope are
tested without Store, I/O or telemetry. Declaration bounds are not allocated
capacity; fresh causal content is not SQL/disk/worker evidence. Historical
artifact source pins remain immutable rather than being relaxed for new code.

Koru Voice activation adds three pure boundaries. koru-voice-ui tests the
pill's state, shared draw/hit geometry, every language, and real raster
output at representative scales without opening a microphone, Store, browser,
vault, or model cache. The switch and chord for dictating into other apps are
on Settings' Voice page, so koru-settings-ui tests them: with a Global link of
its own, and handed to a host that holds the link (Koru). Agent hotkey tests use an in-memory registrar and
command queue, including pre-ready enqueue, post failure, rapid replacement
and stale generations. Coordinator tests fake RestoreHint, accessibility,
Voice and insertion, proving preparation performs no UIA work and a focus race
refuses before Begin. Real RegisterHotKey, UIA restoration, secure desktop and
application compatibility remain machine acceptance.

Plan 1.6 adds colocated Voice HUD tests. koru-voice-ui pins all four lifecycle
states, every language, representative scales, real WGPU pixels, 0/8 meter
boundaries, shared draw/hit geometry, and proves level-only updates reuse label
layout. Agent's voice_window tests pin one terminal
deadline, active-state replacement, physical-position/logical-size mixed-DPI
geometry, and counters showing no creation, draw, redraw, deadline, animation,
or level work while hidden. koru-window pins that its passive style preserves
existing extended styles. An ignored interactive Windows harness uses the real
UIA backend and a minimal native NOACTIVATE popup to re-prove the exact root,
PID, and focused element through native reveal, updates, click, and hide. It
does not exercise VoiceWindowHost, the GPU reveal, Agent snapshot dispatch, or
real HUD pixels/Finish; Plan 1.7 owns that product-path proof.

Accessibility (Plan 1a.1) is split the same way, and the split is the point.
Everything above the platform runs in `cargo test --workspace` against
`koru_window::AccessibilityProvider`, a trait whose real implementation needs
an event loop, a window and an attached screen reader: identity that survives a
rename, a reorder and all eight languages; two windows never answering each
other's ids; a closed menu not handing its queued action to the one that
replaced it; and a counter proving a caret blink or a UIA query builds no tree.
`accessibility::tests::every_window_the_host_creates_is_accounted_for` keeps the
reveal audit true by counting the window-creation sites in `app.rs`, because a
provider can only be installed while a window is still hidden.

What that cannot establish is whether an *external* client sees any of it.
`crates/koru-workspace-host/tests/accessibility_native.rs` is the separately
invoked lane — `cargo test -p koru-workspace-host --test accessibility_native
-- --ignored` — and it is a real UI Automation client in the COM multi-threaded
apartment: it reads the window root's `AutomationId`, finds a control by
`FindFirst` on that property, and invokes it. It also sets
`KORU_ACCESSIBILITY_DUMP` before it starts and asserts that a real client
attaching produces **exactly one** snapshot dump with no accessible name in it —
the only path a person will ever take to one, and the only place it can be
tested end to end. It opens a real window, which is why it is `#[ignore]`d. It proves nothing about what a screen reader *says*;
Narrator and NVDA runs are a person's, by hand.

The save status (Plan 1b.4) is split three ways, and each layer proves
something the one above it cannot. `crates/koru-workspace/src/durability/`
drives **two real `StoreSession`s over fake links**, acknowledges one, and
asserts the other still says its work is owed — *another document's
acknowledgement cannot establish success*, tested against the Store's own
bookkeeping rather than against a struct's fields. `apps/koru/src/mainview/
accessibility/persistence/` arms each of the seven states as a plain
`Durability` value through the real `View::set_durability` seam and asserts the
sentence a screen reader would be given, that the ordinary saving cycle
publishes no announcement at all, that a failure and a recovery each change the
announcement exactly once, and that no semantic query takes a durability
reading of its own. Neither layer can establish that a live region reaches a
client, so the interactive lane above now also registers a real
`IUIAutomationEventHandler`, changes one label and asserts the event arrives —
then republishes the identical label twice and asserts silence. Whether
Narrator or NVDA chooses to *speak* a polite region is a person's check, and
nothing automated stands in for it. The live reopen/restart retention proof
needs a real Store on a real root, which ordinary tests must not touch: it is
checked by hand.
`crates/koru-workspace-host/tests/accessibility_onboarding_native.rs` is the
same lane for the **first-run** window, and it hosts the real `OnboardingView`
rather than a fixture: a client finds *Continue offline* by a locator it builds
itself, presses it, and then checks that the welcome screen's control is no
longer findable while the Profile step's is. Two things about AccessKit were
established there rather than by reading the crate — that a `Role::Label`'s
accessible name comes from its *value*, and that live regions work on Windows
and follow the name. Both are in `guide/contributing/deps/ACCESSKIT.md`.

## Testing

Plan 13A's colocated account-session and account-wire tests consume the frozen
issuance vectors through real signing, the existing purpose-isolated verifier,
strict DTO decoding and the actual rate subject/encoding/crypto path. The rate
counter/window backend is an explicit in-memory port. Signature tests preserve
all bound claims and distinguish the 600-second producer from the existing
900-second verifier ceiling; whole-second expiry overflow cases do not imply
that the signer accepts timestamps outside the verifier's millis domain.
Response tests explicitly separate structural refusal from checks requiring
verified claims/current route context. No new test starts a Store, reaches a
database/provider, sends telemetry or claims HTTP issuance/worker/mobile proof.

Account creation's runtime fixtures use fake HTTP, clock, SDK, vault and
browser listeners to prove exact decision/exchange retry through cancellation
and uncertain responses. The hosted side's own fixtures live with the hosted
service. None of these claims a real browser, Google account, OS vault or
physical-device journey. Rust and Kotlin decode the same generated
confirmation/cancel command fixtures.

`koru-mobile-host/src/account/tests` exercises the platform mailbox with injected
credentials, service, clock and inventory rows; the composed native fixture uses
the production account service with fake HTTP and SDK/vault responses. These
tests never open a Store, vault, browser or on-disk database. Runtime's explicit
`test-support` feature exposes its in-memory lifecycle journal and trust repository to that
composition. Rust and Kotlin consume the same account command fixtures under
`contracts/testdata`; generated Swift fixture execution remains I6 unrun.

`koru-mobile-host/src/trust/tests.rs` uses the actual in-memory shared trust import
transaction and fake legacy-file/archival effects. It checks signed QR grants,
revocations, preserved identity/revision, corrupt-source refusal and startup
after commit-before-rename interruption. Runtime migration tests inject a SQLite
trigger failure after insertion and prove rollback leaves no conversion marker.
Existing enrollment commit/replay/JTI/reconciliation tests remain shared.

Plan 1.10 directory fixtures construct the full frozen six-table schema 4 in
memory, seed real signed QR/enrollment records and replay bytes, then compare
schema 5 with a fresh repository and every preserved row. They exercise
monotonic version fences, lost-ready acknowledgements, namespace/active-pointer
foreign keys, independent legacy retirement and transactional target-set
rollback. Credential persistence tests inject vault/directory failures and
termination boundaries, including an older same-account Auth Identity surviving
a replacement attempt. Hosted inspection fixtures compare every session field
before/after current-secret success and previous-secret/device/owner/state
refusals, count one session read, and prove source limiting precedes storage.
The inspection route emits no activity fact and does not exercise refresh.
Android tests preserve independently seeded v1 ciphertext compatibility and
v2 logical-entry authenticated-data isolation with injected wrapping keys.
None of these tests uses real vault storage, Google, Store content or physical
upgrade/QR/Apple execution; those remain separate acceptance evidence.

The suite is the spec — thousands of tests, with no GPU required for the full
workspace run. The exact count changes with each landed plan; obtain it from
`cargo test --workspace -- --list` filtered to `: test`. What lives where,
and why:

| Location | Covers |
| --- | --- |
| `crates/koru-core/tests/convergence.rs` | two replicas merging: text, marks, pills, tree shape, the orphan policy, undo semantics |
| `crates/koru-core/src/explore/tests.rs` | the Explore projection: ids, tree order, ordinals, the move translation |
| `crates/koru-core/tests/structural_ops.rs` | split, merge, indent, reorder |
| `crates/koru-core/tests/query.rs` | `TaskQuery` filters and `TaskSummary` resolution |
| `crates/koru-core/tests/text.rs` | marks, runs, the anchor, `Utf8Pos` |
| `crates/koru-core/tests/schema_version.rs` | which build may write to which document |
| `crates/koru-docstore/src/lib.rs` | recovery, quarantine, backup rotation, a damaged peer log |
| `crates/koru-workspace/tests/opening.rs` | what a session reports, and what read-only refuses |
| `crates/koru-workspace-host/src/cli.rs` | every accepted flag, and what a rejected one says |
| `apps/koru/src/tests.rs` | the key map — see ADR-17 |
| `apps/koru-agent/src/reminders/tests.rs` | deterministic reminder reconciliation, cursor safety, floating-zone resolution, missed policy, activation validation and fake native diffs |
| `crates/koru-account-runtime/src/account/tests.rs`, `account/lifecycle.rs`, `enrollment/tests.rs`, `identity/tests.rs` | moved account, lifecycle, enrollment and SQLite trust expectations; fake hosted calls and vault, dev-only loopback callback fixtures, isolated temporary trust databases |
| `apps/koru-agent/src/account/delivery/tests.rs`, `identity/tests.rs` | desktop callback conversion and browser-response bytes without opening a browser; retained protected-key adapter tests |
| `crates/koru-editor/src/rowlayout.rs` | inline boxes land at their anchors |
| `crates/koru-editor/src/paragraph.rs` | cluster and word motion, and where a line ends |
| `crates/koru-editor/src/accessibility/tests.rs` | the index mapping between Koru bytes, parley clusters and AccessKit characters, against **real** layouts: every caret position round-tripping in Hangul, Cyrillic, a decomposed Latin letter and a skin-tone emoji; the layout strut never reaching a screen reader; an empty paragraph publishing one empty run; run ids stable across publishes and distinct between paragraphs |
| `crates/koru-editor/src/accessibility/projection/tests.rs` | what a publish *costs*, against a real 1,000-paragraph document and a real reflow: activation is O(the document) and a keystroke, a caret move, an idle frame and a scroll are not; an off-screen paragraph is discoverable and reveals its text when scrolled to; no run links to a run that was never published; RTL and mixed-direction paragraphs are covered exactly by their runs; a 2,000-character unbroken run is split below the `word_starts` cap |
| `crates/koru-editor/src/accessibility/actions/tests.rs` | what an assistive technology may ask of a paragraph and what it may not, against a real `Editor`: a focus request that moves the keyboard and **not** the caret, a selection that lands on exactly the bytes it named, a range naming runs the view never published refused rather than clamped, a range belonging to another paragraph unable to truncate this one, and — the shape of the read-only guarantee — every action a client can send leaving the document's bytes and its Loro version untouched |
| `crates/koru-editor/src/accessibility/events/tests.rs` | that every update a real editing session produces is coherent and says something (a keystroke, a split, a merge, an undo, a redo), and that each of the four wrong shapes is refused: a selection naming a run this update removes, one naming a run nothing published, one reaching into another paragraph, and a paragraph both published and removed |
| `apps/koru/src/mainview/accessibility/document/tests.rs` | the **shipping window** publishing a real document, read back through a client model built from the real `TreeUpdate`s: movement by character, word, visual line and paragraph agreeing with the published caret; an AT `SetTextSelection` followed by real typing; split, merge, undo, redo; the five §5 peer cases through the real in-memory CRDT import path; both halves of the peer-edit speech policy; a departed paragraph refused; and the counters — a keystroke publishing 3 node ids of a thousand paragraphs and shaping 1, a caret move 1 and 0, an idle pass none |
| `apps/koru/src/mainview/accessibility/document/native.rs` | `#[ignore]`d, and **inside the binary** because `apps/koru` is a `[[bin]]`. A real container window hosting a real `MainView`, and a real out-of-process UI Automation client that finds a paragraph by `AutomationId`, reads it through `GetText`, `Select()`s a range, types over it, undoes, and receives the native text and selection events. Plan 1b.3's gate; the manual half is `docs/features/accessibility/README.md` |
| `apps/koru/src/mainview/accessibility/integration.rs` | **where the surfaces separate plans built meet**, driving a real `PaneAccessibility` and applying the real `TreeUpdate`s into a client model: two windows over one document as two sets of paragraphs; the same document in two tabs; a document vanishing beneath a modal, refused by the host while it stands, and coming back with the caret; a closed menu refused **by the host** and not merely declined by the menu module; the occurrence map settling across ten menu openings and twelve tab switches; a save acknowledgement and a keystroke not republishing each other; and what a menu over a thousand paragraphs costs. ADR-343-retiredsurfaces |
| `crates/koru-workspace-host/src/accessibility/dump/tests.rs` | that a default snapshot dump carries identity, order, geometry, state, actions, selection and counts — and **no label and no document text**, asserted by searching for the fixture's own strings |
| `apps/koru-document/tests/accessibility_text_native.rs` | `#[ignore]`d. A real window, a real `Editor` over a synthetic fixture, and a real out-of-process UI Automation client reading text, checking the caret, selecting, typing over the selection and **receiving** the two native text events through a registered `IUIAutomationEventHandler`. Plan 1b.1's gate; the verdicts are in `docs/features/accessibility/TEXT-CAPABILITY.md`. Plan 1b.2 added T9 — the window is asked for a dump and the same update is then measured through UIA, so the dump is checked against the platform rather than against itself — and T10, an inline object found by its own locator, named by its own caption, and still there after a keystroke in the same paragraph |
| `crates/koru-workspace-host/src/onboarding/accessibility/tests.rs` | the first-run controller's tree, screen by screen, on the account-free route: every control the keyboard can reach also being in the tree; a transition retiring the previous screen's identities and a stale request being refused rather than routed to the control that replaced it; empty and blank-looking names exactly as the form already handles them; a creation in flight and a failed one announcing themselves; a retry producing one Profile and not two; focus resolving into the tree; identities byte-identical across all eight languages; and the projection raising no typed action and no telemetry |
| `crates/koru-workspace-host/tests/accessibility_onboarding_native.rs` | `#[ignore]`d. A real first-run window hosting the real `OnboardingView`, and a real out-of-process UI Automation client that finds *Continue offline* by a locator it builds itself, presses it, and confirms the screen that went is gone. Plan U0.1's gate; the manual half is `docs/features/accessibility/README.md` |
| `apps/koru-document/tests/accessibility_text_native.rs` | `#[ignore]`d. A real window, a real `Editor` over a synthetic fixture, and a real out-of-process UI Automation client reading text, checking the caret, selecting, typing over the selection and **receiving** the two native text events through a registered `IUIAutomationEventHandler`. Plan 1b.1's gate; the verdicts are in `docs/features/accessibility/TEXT-CAPABILITY.md` |
| `crates/koru-editor/src/components/` | each picker's keys, filtering and hit-testing |
| `apps/koru-agent/src/global_input/tests.rs` | global press/release/timeout/cancel semantics, zero idle work, exact-target refusal, Unicode insertion, direct-insertion refusal/partial outcomes, and privacy, entirely behind fakes. The Windows adapter also has pure native-to-Agent mapping tests in global_input/windows/tests.rs, preserving every refusal, target state and delivery status. Plan 3.1 added the two the extraction needed pinned before anything moved: the platform's **own** re-proof inside `insert_unicode` refusing separately from a rejected or partial count, and a target that goes stale *after* a successful restore still being refused at commit with the platform never reached |
| `crates/koru-windows-input/src/windows/tests.rs` | the pure classifiers, which is all of that file that can be tested without a desktop: the UTF-16 input pairs, the three `SendInput` counts, and what a root handle and a pid can and cannot tell apart. Plan 3.1 added the **limit**, written down rather than left to be found — a root `HWND` recycled inside *one* process passes `classify_restore_hint`, and it is the target capture's `still_same_root` that catches it, because a hint corroborates and the element is the identity |
| `crates/koru-windows-input/src/windows/native.rs` | `#[ignore]`d, and the only test in this tree that sends **real keystrokes**. It creates its own top-level `EDIT` window, proves the foreground and the focused control are ones *it* created in this process, and then drives the shipped mechanism: one synthetic phrase delivered complete and exactly once into that control, read back through the captured element's own `ValuePattern`; a foreground change to a second window of its own making the same target `Changed` and the delivery refused with the control untouched; and a destroyed target refused. **It is not Plan 3.1's baseline** — that needs a real third-party application in an exclusive session and is run by hand;
  live traps are `guide/contributing/deps/WIN32.md`. Windows' foreground lock is what makes it safe to leave here: run from a console that is not in front, it stops at its own guard and types nothing (`guide/contributing/deps/WIN32.md`) |
| `apps/koru-demo/src/{cli,locator,select,supervise,wait,instance,recording}/tests.rs` | the accessibility runner, **entirely pure**: no window, no COM, no disk, no rendezvous. The locator grammar and what `*` may and may not stand for; two matches failing with both candidates named and a candidate printing nothing that could be a document title; a disabled or off-screen control being a different answer from a missing one; a match in a *second* Koru refused by name; waits over a fake clock that spend no time; and the supervisor — control coming back from a provider call that is still running, a fresh apartment answering while the first is still stuck, the abandoned one's late answer never reaching a later call, the abandonment budget, an unblocked worker giving its apartment back, and a drop that does not wait. **None of it proves anything about COM**: a condvar is not a wedged provider, and the file says so. Plan 4.2 pairing tests inject frame timestamps: the first encoded frame is origin, a delayed/dropped frame is not assumed constant FPS, fractional DPI and title-bar height are recorded not applied, a resize fails as `capture-geometry-changed`, required JSON fields are present, and a title stuffed into a locator is dropped. Plan 4.3 outcome tests cover encoder-unavailable, capture-not-ready, finalize failure, target close, cancellation, and that record/test share compiled case steps — none of them open a window or send input |
| `apps/koru-agent/src/dictation_coordinator/tests.rs` | disabled/consent/observer gates, hold and toggle, policy revocation, stale hold flights and Voice generations, worker failure/reconnect, target loss, content-free wake coalescing, and at-most-once final insertion; `koru-dictation` has `no-engine`, so no microphone or worker is reachable |
| `crates/koru-voice-client/src/tests.rs` | real local IPC framing plus deterministic transport interleavings: queued disconnect before dequeue, link retirement after Begin write before binding, and last-owner drop before send; the worker is a socket fixture and opens no microphone |
| `crates/koru-agent-wire/src/tests.rs` | exact protocol JSON/round trips, including v22's content-free routed Dictation gestures and lifecycle states |
| `crates/koru-workspace-host/src/app.rs` tests | routed Dictation same-key adoption versus different/commanded refusal, plus Agent-link loss cancelling without commit and allowing a fresh route |
| `crates/koru-api-client/src/settings/link/tests.rs` | confirmed settings send ownership, exact echo, refusal/disconnect classification, stale generations, safe queued timeout, retry/restart, and result-before-wake ordering |
| `crates/koru-delegate-runtime/src/tests/schedules.rs`; `crates/koru-delegate-sqlite/src/claims/tests.rs` | deterministic schedule planning and execution: run/missed/run, atomic due-plus-representative-miss crash recovery, busy admission, final-clock advance and rollback, post-claim capture retry, per-occurrence context pins and failures, authority edits, handoff ownership, crash reconciliation, duplicate wakes and per-schedule fault isolation |
| `crates/koru-delegate-host/src/schedules.rs` / `scheduler.rs` / `actor.rs` / `roots.rs`; `apps/koru-store-server/tests/api.rs` | exact room selection, reconnect/close behavior and deadline-blocked healthy idle in the host; short pre-claim admission versus per-scope post-claim reservations; noncreating temporary-scope planning; Store integration proves the content-free catalog subscription wakes for create/delete/restore/import while blocking when healthy |
| `crates/koru-settings/src/authority/tests.rs` | startup side-effect/persistence ordering, both compensation directions, double-failure reporting, and explicit retry repair through a pure no-disk seam |
| `apps/koru-agent/tests/gateway_{sync,ai,settings,catalog_events,host_parity,lifecycle}.rs` and `apps/koru-agent/tests/lifecycle.rs` | the **Gateway parity battery** — a real host process on a temporary root, and a real Agent supervising one. **The suites moved here in Plan 7**, out of the gateway crate, when the standalone binary they used to spawn was deleted; they now run against the Agent's worker roles, and `sessions_ipc.rs` and `sessions_switch_latency.rs` arrived the same way from the session host crate. Sync and durable acknowledgements, AI streams, catalog and events, settings, the workspace operation against a real session host, and `gateway_host_parity.rs`: the published discovery record across a restart, the Tasks query port answering through the host, and the account composition staying unavailable. This battery is what the Gateway rehost was compared against, and it stays the contract for the composition the Agent now hosts. **Since Plan 4 no gateway case in `lifecycle.rs` can be skipped** — the child is `koru-agent.exe --worker gateway`, so the image under test hosts the role and there is no sibling to be missing. Three cases were added with the supervision: an unrequested shutdown, asked in its `only_if_idle` form exactly as an authorized caller would ask it, recovered from by the supervisor with **no ensure sent**; the Agent answering a `Status` question and a routed dictation state promptly while its gateway is still starting; and two rooted Agents each supervising their own child |
| `apps/koru-agent/tests/gateway_recovery.rs` | the **recovery battery**. Plan 6 wrote it as a comparison — every assertion run twice, against the standalone `koru-api-gateway.exe` and against a real Agent supervising `koru-agent.exe --worker gateway` — and that was the evidence the rehost changed nothing. **Plan 7 deleted the standalone binary and with it the second arm**, so what is left is not half a comparison: it is the recovery contract of the host that ships, and the assertions are the ones both hosts passed. `Host` starts an Agent on a temporary root, kills whichever process is serving, and waits for the supervisor to put service back. **The kill goes through the published record**: `instance_id` is `"<pid>-<millis>"`, so the pid of the process actually serving is already on the record a client holds, and the fixture owns a `Child` for the Agent and never for the gateway — the honest shape, because the gateway is the supervisor's child, not the test's. Nothing here restarts a gateway; a test that started the replacement itself would be proving its own fixture. The classes: the published record's contract half surviving and its identity half not, with the predecessor's credential refused; a durably acknowledged edit coming back **exactly once**; a confirmed settings write settling **once** and never being replayed onto a value chosen after it; a catalog watch re-established and the activity written before the kill still readable; a workspace removal landing once or not at all; and the Tasks port and the vouched boundary answering identically. Three cases exist only in the supervised shape and say why at the case: a live PTY session surviving a Gateway death (the ADR-280 distinction), two roots recovering independently, and the Agent-and-sessions survival check that every parameterized case calls. What is *not* armable — AI streams under a supervised child, workspace migration without a first-party grant, and killing the sessions worker from outside — is named per case and carried into docs/contributing/release/VERIFICATION.md |
| `apps/koru-agent/tests/gateway_worker_process.rs` and `apps/koru-agent/src/gateway_worker/tests.rs` | the **gateway worker role**: real `koru-agent.exe --worker gateway` children on temporary roots, with the suite playing the Agent at the other end of the private bridge. Exit 2 and the role's own usage — never the Agent's help — for an unknown role, a misplaced `--worker`, an unknown role argument, a flag where `--root`'s path belongs, and a missing or malformed bootstrap; exit 1 for a bootstrap describing another image, channel or root. A valid bootstrap serves, publishes the launch id it was given, leaves the Agent's single-instance endpoint bindable and `<root>/agent/` absent, and stops when the parent lets the bootstrap pipe go. Non-ASCII rooted paths included. The colocated half pins the strict parser and, by reading `main.rs`, that `dispatch` still precedes the Agent's CLI, log sink, singleton claim and Windows identity self-restart — an ordering no type can hold |
| `crates/koru-delegate-runtime/src/tests/` | the **orchestrator over fakes**: an in-memory ledger (the real `RunsDb` on `:memory:`, wrapped to record write order and fail one on demand), in-memory Run documents, a scripted session host, a capture that pins everything, a bus that records every fact, a counted sleep and a stepped clock. §7.1's four steps in order with a failure injected at each (a capture failure abandons the request naming the item and no document exists); the key bound before the host is asked; the preamble, the run line, then the objective; a busy scope warning and proceeding; every §7.5 row with tool completions coalesced and deltas never written; D29; both §7.4 fences and a takeover-boundary cancel that never terminalizes; repeated, corrected and late usage with the retry reusing its event id; commit-then-queue-then-publish-then-acknowledge and a lost publication retried under the same id; every §7.6 lookup answer including the bounded re-ask and *prior attempt unknown* never auto-resumed; a privacy sentinel through a whole run; and a dependency fence excluding every window and transport crate. The one disk exception is the working folder admission canonicalizes, under a directory named for the process |
| `apps/koru-agent/tests/delegate_worker_process.rs`, `apps/koru-agent/src/delegate_worker/tests.rs` and `crates/koru-delegate-host/src/tests/` | the **delegate worker role**: real `koru-agent.exe --worker delegate` children — the strict refusals with the role's own usage, and parent death by EOF stopping a worker cleanly while it still waits for its peers; a real Agent on a temporary root supervising the sessions, gateway and delegate workers, `POST /v1/runs` against the Codex fixture with `CODEX_FIXTURE_TURN=complete`, the run reaching *finished needing attention* with its usage recorded, the `runs.db` attempt row and the Run document agreeing on status and attempt, the stream replaying from index 0, cancel ending it, no objective or path in `koru-delegate.log`, and `koru-agent status` naming the role; and a killed worker restarted within budget with the run it was driving reading `Interrupted`, never `Failed`, once its session is gone. The colocated halves pin the strict parser, the bootstrap's redacting `Debug`, the rooted endpoint and the dependency fence |
| `apps/koru-agent/src/gateway_host/tests.rs` | the **gateway supervision adapter**, entirely through fixtures: a scripted supervision and two closures, so nothing spawns, opens a Store or touches the disk. The three fencing properties are pinned apart from each other — an owner stop that is deliberately *not* generation-fenced and ends whichever child is current; a role operation that *is* fenced and is refused once its child is replaced; and the graceful-stop adapter, whose `discover` seam is an `FnOnce` so "check A, then reach for authority again" cannot be written, and which is proved to send no shutdown at all when the published launch is not its child's. Beside them: a concurrent ensure coalesced into one answer, a restart invalidating it, a readiness failure, a stale record never answered with, an unsupervised endpoint never adopted, an exhausted budget revived once and then reported, an ensure refused inside an update hold, an aborted update resuming, and an exit nobody requested recovered from like any crash |
| `crates/koru-api-gateway/src/bootstrap/tests.rs` and `src/composition/settings/tests.rs` | the supervised refusals — a bootstrap for another channel, bridge version or root, and that the fingerprinted root is the *store* root — plus the session-bridge endpoint agreeing with the host's on a rooted and an unrooted run, the start-on-login sibling rule, and a rooted run keeping its settings under its own root. All pure: no process, no Store, no real preferences path |

Plan 10's colocated `cloud` suites freeze strict claims, transcript/framing,
client route verification, current-authority refusals, monotonic deadlines,
generation drain/fencing, strict provenance and old-writer/control gates.
They use memory only. The additional persistence proof runs explicitly with
`cargo test -p koru-store-sqlite --features disk-tests --lib cloud_restart`:
set an absolute `KORU_ROOT` ending in `target/plan10-test-root` first. It creates
one named temporary child, uses the real Store apply/flush port and reopens
the files; no running Store or default installation is discovered.

The web clipper's publication has its own persistence proofs, run apart from
`cloud_restart` and never in the same command:
`cargo test -p koru-store-sqlite --features disk-tests --lib web_clip`, with
`KORU_ROOT` set first to an absolute path ending in `target/web-clip-test-root`
(any absolute folder named `target` will do, for example one under
`.dev-data/`). The in-memory `web_clip` tests run in the ordinary suite; the
feature adds the restart proof (an interrupted first write finished after a
reopen, two checkpoints and eight days) and the cost measurement, each under a
named temporary child of that root.

Two rules that are easy to break by accident:

- **Tests must not touch disk** — with four deliberate exceptions, each under
  a temp directory named for the process: `crates/koru-docstore`,
  `crates/koru-workspace/tests/opening.rs`, and
  `crates/koru-workspace/src/store/tests.rs` (the persisted-outbox recovery
  seam), where the thing under test *is* what happens on disk; and the
  atomic-persistence proofs for the session host's registries and the
  settings authority (UI-refactor program, rev 4 §6), where
  staged-write-and-rename *is* the thing under test — those stay minimal,
  and their ordinary policy/state tests stay pure. No test, ever, resolves a
  real preferences, local-app-data, Agent, or Store path.
  Everywhere else, only `Session::open` reaches a
  workspace directory and `koru-workspace-host`'s `App::new` is its only caller.
  `apps/koru/src/tests.rs` uses a `Harness` that bundles a document with a
  `Leaf`, since a view borrows a document rather than owning it — and a
  `Leaf` rather than one view, because Tab means different things in the two
  and a harness that skipped the dispatch would pass while the app was broken.
  It is deliberately a *bare* `Leaf` and not the container: a leaf on its own
  still believes it owns the window, so every coordinate in that file stays
  window-origin. What the container adds is proved separately, in
  `apps/koru/src/mainview/tests.rs`, by driving one click through both paths
  and comparing.
- **The theme is a process-global `AtomicBool`.** Any test that flips it must
  take the shared mutex in `apps/koru/src/tests.rs`, or it races the others
  under cargo's parallel runner.
- **The suite still lives in one file, in the manager.** It should be three, one
  per crate that owns the behaviour it drives; splitting it is the last piece of
  this refactor and is on the roadmap. Everything it covers runs
  through the public API of the crates below, which is a stronger check of the
  split than in-crate tests would be — but it is not where CLAUDE.md says tests
  belong.

Run them as described in the [contributor guide](README.md#testing-and-implementation).

### Android account adapter boundaries

OAuth Plan 2.1 exercises the same set scheduler through two fixed effect lanes.
Injected barriers hold one member before releasing its HTTP/ceremony result;
fake time drives independent retry deadlines. Tests assert that a sibling can
complete before the held effect is released, unchanged members retain their
proof and backoff, and stale selection/member incarnations cannot recreate
removed intent. The production dialogue fixture commits to an in-memory trust
repository, drops Complete, then replays the exact Begin; an early offline retry
must not replace its attestation or candidate. `enrollment::Driver` lets the real
Agent and mobile adapters compose this same controller with injected effects;
it is not a test implementation of the scheduler. The shared fixture is exported
only under runtime's existing `test-support` feature, enabled by the Agent and
mobile host dev-dependencies; production defaults do not enable it. Its directory
is the actual in-memory schema 5 implementation, while ceremony and provisioning
effects are injected and are not evidence of physical trust exchange. These checks leave physical
network, provider, vault and Apple behavior unverified.

Plan 1.8 adds pure `AccountPresentationTest` fixtures for zero-Profile accounts,
single authorized selection, stale generations, cursor gaps, live retry
backoff, terminal vault failure and logout admission. Locale tests compare every
account key, duplicate keys and format placeholders in eight resource sets.
Rust and Kotlin decode the same `account_empty_profiles.pb` fixture; the host
mapper separately proves that zero choices preserve the shared display name.
Injected Compose instrumentation tests use a plain Application so test launch
cannot initialize the real Store, account container, provider or vault. Compiling
those tests is recorded separately from connected execution, which needs a
device. A barrier fixture pauses mobile admission between enqueue and requester
registration, proving poll cannot split those effects. Shared ownership fixtures
cover retry-held envelopes, requester isolation and terminal failure without a
result. Existing QR migration/admission tests remain shared and unchanged.

`AndroidAccountAdapterTest` uses a fake dialog, coroutine clock and vault to
exercise non-consuming prompts, lost JNI acknowledgements, cancellation races,
foreground changes, bounded provider clearing and exact vault-effect replay.
`AccountCredentialVaultTest` uses injected memory storage and wrapping keys with
real AES-GCM; it checks rotation, missing-key failures and namespace isolation
without opening Android Keystore or writing a file.

The process-death evidence is split deliberately. Before remote commit,
`production_native_cancel_removes_prompt_and_refuses_late_sdk_result` in
`koru-mobile-host/src/account/tests/production.rs` proves cancellation cannot
commit a late SDK result. After remote commit but before vault acknowledgement,
`production_native_replays_lost_http_and_waits_for_platform_vault_ack` proves the
living worker retries the exact exchange and waits for durable storage; the JVM
replacement fixture proves an empty vault starts signed out with no pending SDK
continuation. After a vault write, that composed Rust fixture creates a fresh
account service, restores the credential and rotates refresh without another
SDK flow; the JVM vault fixture independently proves a new wrapper can load the
committed encrypted entry. These fixtures do not simulate Android process
killing or Google's UI. Actual three-boundary process death, Activity rotation,
Keystore failures and retained QR sync remain device checks in the
[Android README](../../apps/android/README.md).

---

## `-p <crate>` and `--workspace` do not compile the same crate

Cargo unifies features across whatever is in the build, so a crate compiled
alone and the same crate compiled inside `--workspace` can differ. It has bitten
in both directions, and each direction hides the other's bug:

- **The workspace supplies a feature the crate never asked for.**
  `koru-session-runtime`'s `agent-client-protocol-schema` turns on
  `serde_json/preserve_order`, which swaps `serde_json`'s object map from a
  sorted `BTreeMap` to an insertion-ordered `IndexMap` **for every crate in the
  build**. JSON key order therefore depends on what else was compiled. Anything
  whose *bytes* are a contract has to be independent of that:
  `koru-workspace-crypto`'s `vectors::canonical` sorts before rendering, and its
  published vectors are stable under both. Anything whose bytes are not a
  contract should compare parsed JSON rather than a literal — pinning bytes
  pins the build shape too. A binary built alone with `-p`, as a container
  image usually is, does **not** get the feature.
- **The crate needs a feature the workspace happens to enable.** `cargo test -p
  koru-account-session` does not compile: its tests need
  `--features test-support`, and only something else in a workspace build turns
  it on.

So a green `cargo test --workspace` is not evidence that a crate builds alone,
and a green per-crate run is not evidence about the bytes it produces in the
suite. When a JSON assertion fails in one and passes in the other, this is why.

**Product feature flags are the one place this is used on purpose.** Every
crate that reads a `koru_features` flag turns on `koru-features/testing` in its
own `[dev-dependencies]`, so `-p <crate>` and `--workspace` agree: under it the
default is every surface on and the environment is ignored, and a test that
means the simplified product calls `koru_features::testing::with(
Features::ALL_OFF, …)`, a **thread-local** override — it does not reach a
thread the test spawns. A dependency's feature is unified into a build only
when that build compiles dev targets, so `cargo build` and a release never see
it. See [product feature flags](FEATURE-FLAGS.md).

---

## A test that passes here and fails on CI

CI's Windows runner has four vCPUs and no GPU. A workstation has many cores and
a GPU, so a test that needs something to still be running 160 ms later, or a
child process to answer within 5 s, never misses here and misses there — and
`cargo test --workspace` stops at the first failing binary, so one such test
hides every binary after it.

`scripts/dev/ci-like.ps1` runs the suite the way the runner sees it: every test
process pinned to four logical cores (the Agents, workers and fixtures it starts
inherit that), `KORU_NO_GPU_WARMUP=1` as `ci.yml` sets it, each binary from its
package directory, a few rounds each. It reports which tests failed and how
often, and keeps only the failing runs' output.

```powershell
scripts/dev/ci-like.ps1                                   # the workspace
scripts/dev/ci-like.ps1 -Package koru-ai-server -Rounds 20
scripts/dev/ci-like.ps1 -Package koru-agent -Target '^sessions_ipc$'
```

Use it before pushing a change to anything timed, and to prove a fix for a test
that only failed on CI: the failure should reproduce under it first, then stop.
A fix that only lengthens a deadline is the last resort — what the test waits
for is usually the thing to change.

---

## Process-global state under test

The release-note generator's stdin test starts a local shell that reads through
EOF and checks the prompt, without invoking an AI service or writing a file.
On Windows it resolves PowerShell under `SystemRoot`: the bare `powershell`
command passed in a crate-only run but was not found by `cmd` in the full
workspace test environment. Keep that fixture independent of `PATH` lookup.
The Kimi Code case inspects the executable and argument vector: it receives the
same descriptor-specific instructions as Codex, as one literal `--prompt`
argument, including checkout paths containing shell operators. No test starts
an assistant or calls a model. Selection and `--yes` refusal are pure tests.
The prompt includes the complete shared writing guide and no Claude command
path, unevaluated command expression, or positional argument placeholder.

ACP diagnostic capture in `koru-session-runtime` uses one process-lifetime
test subscriber and thread-local capture with RAII restoration. A temporary
thread-local subscriber passed alone but missed static ACP callsites when other
tests first registered them concurrently without a subscriber. Dynamic interest
alone did not fix that lifetime race. The permanent test subscriber retains no
events from other threads; do not replace this with a test-thread-count override.


Session-client subscription tests exercise empty-queue condition-variable
notifications without IPC or a process. A wake only rechecks the queue predicate:
it neither means disconnection nor restarts the caller's timeout. The timed
receive uses `Condvar::wait_timeout_while`, matching the predicate loop already
used by blocking receive. Integration assertions report the unexpected receive
result so a transport close can be distinguished from a duplicate catalog event.

Agent unit tests refuse shell creation at `spawn_koru_with_stdio`, before
resolving or inspecting the sibling executable. A full workspace build can put
a real `koru.exe` beside the test binary; its absence is never a test boundary.
Cold workspace launch decisions use an injected launcher to check their exact
root, Profile selector, and stdio policy without starting a shell or Store.

The Agent test constructor also skips reopen-file discovery, so in-memory
account composition never probes the installation's recovery record. The
existing filesystem acknowledgement integration writes its own isolated record
and explicitly supplies `reopen_pending = true`; it still verifies the actual
asynchronous durable removal. A constructor guard must not silently disable the
effect that an explicit integration fixture is meant to exercise.

**The theme is a process-global `AtomicBool`.** Any test that flips it must take
the shared mutex or it races the others under cargo's parallel runner. The same
applies to the clipboard's `CLIP_LOCK`. This is why the test-thread cap in
`.cargo/config.toml` is *not* a correctness device: a suite that adds new global
state adds its own lock rather than lowering that number.

Global-input tests own no process-global state at all. Their press registrar,
key-state source, accessibility targets, and injection results are fakes. Real
RegisterHotKey, GetAsyncKeyState,
input-desktop, UI Automation, and SendInput calls belong to non-rooted
exclusive-machine acceptance. The Windows path opens no OS clipboard.

## The parent-death watcher is shared, and is not joined

Both self-hosted worker roles read one bounded bootstrap line and then keep the
same pipe open, because EOF on it is the cross-platform parent-death signal.
`koru_agent_worker::ParentPipe` owns the named thread that blocks on it;
`crates/koru-session-host` had a private copy of it and of the reader, and the
gateway role would have been the third. Nothing joins that thread — a guard
runs off the thread it guards, and a join on a thread parked in `read` is how a
shutdown wedges. It reports the *end* of the pipe rather than the first byte on
it, which the session host's private copy did not: a stray byte from a confused
parent was a shutdown request nobody sent.

## Killing a host a fixture does not own

`apps/koru-agent/tests/gateway_recovery.rs` has to kill the *serving* gateway
on both host paths, and it owns a `Child` for only one of them: the supervised
gateway is a grandchild started inside a real Agent. Enumerating processes by
command line was the obvious answer and is the wrong one — it is
platform-specific, slow, and a fixture that can find any Koru process can kill
the wrong one.

The pid is already on the wire. `instance_id` in
`crates/koru-api-gateway/src/discovery.rs` is `format!("{pid}-{millis}")`, and
both hosts drive that one composition, so the record a client discovers names
the process that answered it. The fixture parses the first component — with a
named panic, so a change to the correlation id says so rather than killing pid
0 — and one `interrupt` works for both hosts. **This is a property of the
composition, not a coincidence**; if the instance id ever stops carrying a pid,
this fixture is where to look.

## A stop is timed, not just observed

Two suites assert *how long* a stop took, and both bounds are findings rather
than round numbers.

`crates/koru-agent-worker/tests/worker_process.rs` requires a held worker whose
child already exited to finish stopping **in under five seconds**, and a
stalled graceful-stop callback to be bounded by its deadline. Reverted to the
pre-Plan-5 machine and supervisor, each of those fails at exactly 30.0 s — the
public stop's acknowledgement timeout — which is what the wedge cost before it
was corrected. A test that only asserted the final state would pass against
both.

`apps/koru-agent/tests/gateway_sync.rs` requires a gateway with an attached
window to be gone **within ten seconds** of being asked to stop. It took 90.1 s
before the shutdown path started closing its event tails, so this bound is the
regression alarm for that fix; `apps/koru-agent/tests/lifecycle.rs` prints the
same drain on every run beside its own far looser bound, so a slide shows up as
a number in the transcript rather than as a timeout minutes later.

## Worker process fixture readiness

The `koru-agent-worker` process harness starts its optional grandchild before
opening the readiness socket, then writes the token and grandchild identity as
one prepared report. The parent requires the grandchild field when that scenario
requested one. Previously, a slow Windows process spawn could exceed the socket
read deadline after the token had already arrived; the parent accepted that
incomplete report and closed the connection before the grandchild was reported.
This surfaced twice during the dev/global-Voice merge. Readiness now means the
whole fixture exists; increasing the socket timeout would only hide the race.

## M3 compiled workflow verification

The ordinary runner suite now checks strict case selection, fixture identity,
ambiguous-target refusal, content-redacted diagnostics, offscreen reading versus
pointer delivery, and bounded state waits. PageDown tests prove that an unchanged
projection does not receive another navigation key; focus waits do not double-click
while awaiting acknowledgement. The supervisor's new delivery tests hold a fake
provider until *after* timeout or cancellation has returned, then resume it and
assert zero native consequences. These are causal checks, not native UIA evidence.

The shared native crate's pure tests cover UTF-16 units (including surrogate pairs,
combining marks and bidi), accepted-prefix owned-key cleanup, and permit revocation.
The original Agent extraction proof is unchanged. A second explicitly ignored proof
uses owned EDIT windows to exercise the runner's pointer/text/chord boundary:

```sh
cargo test -p koru-windows-input --lib workflow::native -- --ignored --nocapture
```

It requires a foreground console on an exclusive Windows desktop. Ordinary tests
never run it or the compiled live cases. Ten consecutive real case passes, non-default
DPI, long fixtures, save failure, secure-desktop transitions and real screen-reader
checks remain separately recorded acceptance; a pure suite cannot establish them.

The task-rail prerequisite has colocated pure provider tests for all five queues,
shared hit geometry and activation, keyboard reachability, all eight languages,
and retirement of the document tree that previously remained exposed in Tasks mode.

### M3 repetition evidence

Runner report tests serialize into memory, including early preflight failure,
missing-target state, an unfinished reset, duplicate iterations and content
redaction. A checkpoint is progress, not a completed case. Fake UIA and a fake
clock verify that a missing later poll cannot report a previous property as
current, and that reverse page navigation waits for observed progress. Snapshot
tests pin UTF-16 output limits without splitting surrogate pairs and keep
explicit content out of Debug. Neither these tests nor fixture validation opens
a Store, reads/writes a fixture file, or sends native input.

Ten live consecutive runs of each compiled workflow remain separate evidence.
Generated fixtures and a passing pure runner suite do not establish their result.

### Shipping accessibility wrapper

`apps/koru` uses `Host::V = ManagerView`, so provider tests must exercise that
wrapper as well as MainView. The initial live M3 capture saw only the window and
three caption commands: seven missing ManagerView overrides inherited empty/no-op
View defaults, although MainView tests passed. The colocated manager accessibility
suite now covers seating, the real body subtree, caption geometry, focus/actions,
revision changes, retirement draining and the already-forwarded durability state.
It also pins the popout arm's existing unsupported behavior. Action forwarding
uses the View implementation so normal post-gesture request draining runs.
All fixture state is in memory; external UIA capture remains separate live evidence.

### M3 live-boundary regressions

Runner preparation tests model cold paragraphs with no text until page navigation
lays them out. They permit only focus and page keys, refuse wrong identity and a
clipped entry click before delivery, preserve cancellation, and reject reordered
paragraphs before manifest publication. Visibility tests deliberately keep raw
UIA IsOffscreen false for an unlaid paragraph and use actual body intersection
separately from a safe click midpoint. Case-order checks require reading text
after reveal and before editing, including on a fresh reopen.

Editor projection tests move a nonzero pane origin and verify row, text-run,
checkbox and pill bounds translate without reshaping. A MainView client keeps its
existing tree through sidebar and split-pane changes and checks updated body bounds
against the shared drawing clip and paragraph coordinates against hit testing.
These checks exercise the composition absent from the original zero-origin
fixtures. They remain in-memory checks; live capture and native input results must
still be recorded separately.

### Native Bot process acceptance

The old `delegate_worker_process::native_bots` fixture was retired with the
AI/delegate Bot implementation. It does not exercise the native engine and is
not a current acceptance command. Use the engine process and session proofs at
the start of this guide, plus the disposable-root desktop acceptance checklist.
Ordinary AI/delegate tests continue to cover ordinary chats and Runs. Retirement
has no Cargo feature selector; do not add `--features active` or `--features
bots-engine` to current commands.

### Windows Bot chat placement preview

On Windows, `cloud-bot-preview` is compiled into `koru` and `koru-agent` by
default and channel-gated to **Internal** and **Nightly** builds (kept off on
Stable and Beta). `koru.bat root` builds the native `koru-bot-session.exe`
helper alongside the stack with zero external Python, PowerShell, or
`.dev-data\cloud-bot-preview` companion files. Placement tickets
(`vm-<bot>.json`, `vm-<bot>.lock`, `placement.lock`) live under
`<root>\bots\cloud`, and Routine handoff records live under
`<root>\bots\handoffs`, so rebuilding binaries never clobbers live placement
tickets. Use `koru.bat root-open` to reopen without rebuilding.

For a signed-out first launch use `koru.bat root-offline`. It starts a
separate device in `.dev-data\root-offline` with its own binaries in
`target\offline-preview` and placement tickets under
`.dev-data\root-offline\bots\cloud`. It still reads the checkout's
Cloud configuration and keeps any account you sign in to on later launches.
Close the normal root before rebuilding.
To reopen without rebuilding use `koru.bat root-open .dev-data\root-offline`.
For another first-run walkthrough, use a fresh numbered root such as
`koru.bat root .dev-data\root-test1`. Each numbered root under `.dev-data`
gets a separate binary directory and starts signed out. Reopen the same
root with `koru.bat root-open .dev-data\root-test1` to keep its account.
When rebuilding either isolated root with live Bots, existing connections
keep their running `koru-bot-session.exe`. New connections use the rebuilt
helper. Windows may retain the old image as `koru-bot-session.exe.<id>.old`
until a launch after those connections close. Leave it in place for the
launcher to clean up.

For the Cloud test profile, use `koru.bat root .dev-data\root-cloud`.
This profile keeps its own binaries in `target\cloud-preview` and its
placement state under `.dev-data\root-cloud\bots\cloud`. Reopen with
`koru.bat root-open .dev-data\root-cloud`.

Internal Windows builds with `cloud-bot-preview` keep Stripe in test mode.
Use **Test Pod checkout** on a local Bot for the simulator. Verify that the
first check after sign-in offers **Connect to the Cloud Bots test** and
that no successful checkout moves the Bot or creates a placement ticket.

With the account pool configured, **Move to cloud** opens the real move
flow. Check for the Bot’s name and the Light or Desktop choice before
confirming. The hosted service verifies the account grant independently
of checkout. Check that the same menu still works after testing checkout
and that **Move local** returns only the selected Bot. Rebuild both
preview roots when upgrading from older clients. A rebuild refreshes
the account session helper alongside the Agent even with an active
placement. It keeps the existing peer, host pins and Bot tickets.
After a rebuild with an assigned Bot, open **Move to cloud** on a
different local Bot and check the destination before confirming.
Check that an offline Pod stays visible and cannot be selected by mouse
or keyboard. Repeat with all Pods offline. Bring one back, reopen the
picker and check that its modes are available again. Lose capacity after
selection and verify that the move never switches to another Pod.
If Pods fail to load, verify that the account API serving this root
has both the Pod list and session routes enabled.

In New Bot, choose Cloud while signed out and check that the sign-in
prompt opens before creation. After signing in, select Cloud with a
supported provider. Check that both test plans appear and opening either
plan preserves the draft. A created Bot should stay on this device.

With Cloud configured, choose Move to cloud while signed out. Cancel must
leave the Bot local. Sign in should open the same Cloud settings as Welcome.
After signing in, choose **Test Pod checkout** to connect to test checkout.
Changing accounts must discard pending results. Check that a simulated
deployment leaves the Bot local and creates no placement ticket.

#### Hosted placement checks

The following real placement checks require an invited account and a
configured pool. A test subscription alone does not grant admission.

Right-click a local Bot. **Move to cloud** stays visible for an active
Bot. The preview enables it for Grok, Claude and Codex when the slot
is free. Check the disabled reason on an unsupported Bot. In workspace Metrics, check that the
blue cloud appears beside only the placed Bot and clears on Move local,
including when returning to a cached date range. Before confirming a
move, check the destination in the dialog. When the companion offers
both destinations, choose **Use Agent37** for the remote host or
**Local VM** for Firecracker under WSL. Check that both keep the
selected tools through sign-in. A failed remote move must never
start a local VM. Each destination has a separate home and sign-in.

The shared preview supports five remote Bots and one local VM for the
same owner. Each needs a distinct main conversation. Ask the operator
to enable sharing before placing any remote Bot. The companion supplies
an `agent37.shared` marker matching `agent37.host` byte for byte. A missing
shared marker keeps the single-host limit. A mismatched marker blocks
new moves. With all five remote slots occupied, only an available
local VM can be selected. Check that the dialog identifies it as local.
Use **Take control** on each Desktop Bot, reconnect, then move a Bot
local. Check that the remaining remote Bots still stream replies.
Keep the other placements intact.

An outline cloud on a Bot’s avatar indicates a saved placement with a
local listener. A crossed-out cloud and **Cloud connection lost** indicate
that the listener is gone. The placement still counts toward the limit.
Check that reconnecting restores the normal badge and refreshes the
Routine list without resending a message. Never delete a placement file
to make space for another Bot.

Leave a draft in a Bot’s chat, confirm **Move to cloud**, and check the
moving badge on its face and progress immediately above the locked
composer. Switch to another Bot. Its chat should remain usable. With
two available slots, start another move. Check that each Bot has its
own progress and that canceling one sign-in leaves the other intact.

When sign-in is needed, use **Open browser** on the card in that chat.
For Claude, use **Paste code** if the browser supplies one. The completed
card should show a timestamp with no link or code. Check the original
draft is ready to send. Choose **Move local** and check the badge changes
direction and chat unlocks after the return. A delayed move offers
**Check now** to refresh the connection without starting another move.

If the agent fails
to open a session and the guest confirms shutdown, check that Koru says
the Bot stayed here and offers **Move to cloud** again. A lost connection
without shutdown confirmation must still block a second placement.

While the Bot is remote, change only its name in Settings. Reopen
Settings and check that the roster shows the new name and the same
conversation still opens. The working folder and agent stay fixed.
The rename must not start a new guest or change its sign-in.

In the Windows native viewer, switch to **Control**. Copy a short line of
plain text in Windows, paste it into a guest editor with Ctrl+V, edit it,
and press Ctrl+C with the edited text selected. Paste back in Windows.
Check multiline text and Unicode. Only paste text you want the Bot to
have. Merely selecting text, switching to **Watch**, and copying in another
Windows window must leave the other computer's clipboard alone. The
viewer supports up to 65,535 UTF-8 bytes including CRLF line endings.
Files, images and rich formatting do not transfer.

In the Windows native viewer, open **More (…)** beside the full screen
button to compare **Raw** and **ZRLE** under **Compression**.
Each new connection prefers lossless ZRLE with Raw as a fallback.
Select Raw, dismiss the menu with Escape, scroll the same page, then
reopen the menu and switch back without closing the viewer.
The menu's **Last update** footer shows the encoding and
pixel payload of the last painted update in KiB, excluding transport
overhead. An unchanged screen keeps the previous reading. The server
can still send raw pixels. Compare similar changes at the same resolution.
Check that switching between Watch and Control preserves compression,
and that changing compression while watching never takes control.
In full screen, reveal the same controls at the top edge. Check that the
header stays visible while the menu is open and that clicking outside
the menu closes it without clicking in the remote desktop.

Run `cargo test -p koru-bots-engine --features cloud-bot-preview --lib`
and `cargo test -p koru --features cloud-bot-preview --bin koru` for
in-memory checks. The Windows `preview_chat` example checks two streamed
turns with an offline guest. Run it only with the separate operator probe.

For the two-Bot check, build the same example with the preview feature
and use a separate disposable paired operator directory. Leave any
existing companion and its tickets in place. Run `preview_chat.exe paired`
there. Expect two matching streamed replies each for Alpha and Beta,
with each name appearing only in its own replies. The two workers use
separate in-memory session pools. The check refuses a singleton route.
Switch the native viewer from Alpha to Beta and back. Check the distinct
browser markers and workspaces, close the viewer and verify both workers
remain available. A revoked route must refuse new requests. Only the
paired test operator can stop this computer. Move local stays disabled
for the pair. This probe uses synthetic local identities and does not
establish remote account access.

For a headless check, build `cargo build -p koru --features cloud-bot-preview --example preview_desktop`.
Have the paired operator launch `preview_desktop.exe alpha` or
`preview_desktop.exe beta` and supply a one-use viewer ticket on stdin.
The probe checks the expected desktop name and waits for a painted
frame before reporting `READY`. It sends no keyboard or pointer input.

In a separate shared test directory, have the operator prepare all
three synthetic routes before running `preview_chat.exe shared`. Expect two
streamed replies per Bot, labeled Alpha, Beta and Gamma respectively.
Return Alpha alone, then rejoin Alpha and run `preview_chat.exe rejoined`.
Alpha must restart at turn one while Beta and Gamma continue at turn three.
Have the operator launch `preview_desktop.exe shared` once per route.
Each guest uses the same desktop name. A decoded frame checks display
availability. Verify the workspace and browser markers separately to
check that the right Bot received each connection.

In the shared Windows preview, start two moves together. Check that
each sign-in card belongs to the right Bot. Cancel one and verify that
the other can finish. Move three Bots in Desktop mode and check **Take
control** on each. A fourth and fifth Bot should be offered Light only.
Return one Desktop Bot and verify that Desktop is available again.

An optional operator can select one test Bot for an independent remote
computer. Use a matching preview companion with a `signin` command and
its own setup instructions. Koru discovers the operator's
`vm-<bot>.pilot` marker. Selection alone leaves the Bot on this device.
One already placed Bot can stay on its original computer if the Bots
have the same owner and separate main conversations. The offline pair
uses a different mode and cannot share this directory.

Choose **Move to cloud** for the selected test Bot. Complete sign-in
in your browser, reopen Koru and use **Take control** on each Bot.
Confirm that the files and chat replies stay separate. Close the viewer
and choose **Move local** on the test Bot. The original Bot should
remain available. If the connection breaks, keep the ticket in place
until the operator confirms the remote computer has stopped.

Use a Grok, Claude or Codex test Bot with a short main chat and no local
Routines. Choose **Move to cloud**. On a fresh disk, cancel the sign-in
dialog first. Confirm the menu still says **Move to cloud**. Retry and
finish sign-in in the Windows browser using the dialog. The VM checks its
own saved sign-in on subsequent moves. No desktop credential is copied.
For a Codex device challenge, choose **Copy code** and check that only
the code is copied. **Open browser** remains available. After sign-in,
expiry or cancellation, the card must no longer contain the code or copy
action. The clipboard remains under your control.

On a shared host with mode selection enabled, choose **Use Light** on
one Bot and **Use Desktop** on another. Verify chat and a browser-free
Routine on both. Only the Desktop Bot should offer **Take control**.
Move the Light Bot local and move it back with **Use Desktop** to check
its saved profile. Both modes count toward the same five-Bot limit.

In the main chat on an upgraded shared host, pick another model from the
signed-in provider. Verify the change on the next direct message, then
switch back to Default. Peer chats and scheduled runs keep the launch
model. Ask for a Routine with a quantity, such as “Set up a routine to
look for 10 funny jokes every 5 minutes”. Repeating the request should
report the existing Routine. Pause it after testing to stop quota use.

In Desktop mode Grok, Claude and Codex have Playwright for public web tasks. Test a
navigation and a link click, including after moving without local tools.
Automation uses a separate browser context from manually signed-in tabs.

In a second message, ask the Bot to open another public site in a new
tab and list both tabs. Ask it to switch back, then close just the new
tab. Tabs last while that Chromium session is running.

For all three runtimes, **Tools** shows connections from the default
Windows profile. Desktop tools can act on this computer. Remote tools
connect through the Windows helper. Check that unavailable tools show
a reason and stay unchecked, including when using **All** across pages.
Koru Cloud is a separate browser sign-in for read access. Select it only
with a synced test profile and a workspace the Bot can read.
Move with **None** first and verify the tools are absent. Move local
and repeat with one connection checked. Test **All** and then uncheck
one item where several are available. **Full access** is the default
and calls may spend credits. Switch to **Ask first**, request a tool,
reject once and allow a fresh request. Check that this preference lasts.
The Windows helper must remain available. These connections are for
direct chat only. Peer messages and Routines have no access to them.
Wait for the cloud indicator. Check that the same conversation streams a
reply and that no viewer opens. Live sends use the guest subscription.

Create a Routine with the exact objective `Koru clock check` for an offline
timestamp without a model call. Use **Advanced cron** with `* * * * *`
and default model and effort. Close Koru, leave the computer awake and
reopen after five minutes. Right-click the Bot, choose **Take control**,
then open **Files** and **Routines**. Check for a text file per minute.
New preview sessions render VNC directly in Koru on Windows. Hover over
Koru in the taskbar. The remote viewer should have the blue cloud icon
and the workspace should keep its own icon. Check Alt+Tab too. An operator
already running before the update keeps its original viewer until the VM
is moved back. For the native path, build with `koru.bat root` while the
slot is free, then start the VM. The Koru title bar sits directly above
the guest desktop and shows the Bot name and avatar captured at placement. Chromium
starts on a new tab. Choose the full-screen icon or press **F11** to request
the monitor’s pixel dimensions from the VM. Move the pointer all the way
to the top edge, anywhere across the screen. The Koru header appears over
the desktop. Choose **Exit full screen** or press **F11** again to restore
the window. Escape remains available to the guest. While controlling, the pointer moves
locally. Choose **Watch** to release input and **Control** to resume it.
Selecting the active mode again keeps it active. The window's × closes
the viewer and leaves the guest running.

Open a Routine result, expand the duration and choose **View more details**.
Check the Routine filter and the run counts in Metrics. The preview reads
the report from the running guest. Historical reports for a placed Routine
use the guest clock's calendar. The desktop workspace totals do not yet
include guest history.

For a connected preview, inspect an existing successful web run captured
by the updated guest. Compare its active time and recorded calls with
the same date range in the Routine report. Check the tool category and
size coverage. Refresh twice without starting work and verify the totals
stay fixed. An absent usage event must not produce a token estimate.

Send the exact text `Koru browser check` in the cloud chat or use it as
a Routine objective. It opens a temporary page in the Bot’s Chromium
profile, presses Enter on the page’s button and verifies the title change.
It uses no model quota. The test page closes itself after success.
For a public page, send `Koru open https://github.com/`. Check the returned
title and the tab in **Take control**. This exact command uses no model.
With disposable tabs open, send `close all tabs and show only github`.
This chat command opens the destination first, then asks the other tabs
in that browser profile to close. Check **Take control** for any prompts
about unsaved work. A Routine cannot request this action.
Ask for today's top US news with links to test a live Grok answer. Verify
each claim against its source. Keep private links out of prompts. The
Bot’s Chromium profile may already be signed in and page content can be
sent to Grok. Other objectives can use quota every minute. Pause them
individually before ending a test.

### Bot messages and cloud Routines

Use two active test Bots in the same workspace with messaging enabled.
Keep Koru running for both directions. Each Bot reply may use quota.

1. From the local Bot, ask it to say hi to the cloud Bot. Select the Bot
   mention. Open the side conversation and check for an answer. A sent
   receipt alone only confirms that the engine accepted the request.
2. In the cloud Bot’s main chat, enter `Can you say hi to @Scout?` or
   `Message @Scout: What is 2 + 2?`. Replace Scout with the local Bot.
   Select its mention to disambiguate names. Check the side conversation
   for one message and an answer, then send a normal chat to each Bot.
3. In the cloud Bot’s main chat, send `Create a routine every minute to
   Koru clock check`. Confirm one enabled Routine. Repeat the instruction
   and check that the schedule is not duplicated. Pause it after testing.
   For a live test, `Can you create a routine that runs every 5 mins to
   fetch top US news?` uses quota on each firing until paused.
4. Ask Grok to open https://example.com/ with Playwright and click
   Learn more. Check the IANA destination and heading. Automation uses
   a separate browser context from the tabs you open manually.
5. Close Chromium in the VM. From the local Bot, mention the cloud Bot
   and ask it to open koru.do and summarize the home page. Look for a
   sourced reply in the side conversation. Check that closing Chromium
   and using the dock again still allows a direct browser request.

The Windows Agent checks explicit outgoing commands against the active
turn’s Koru tools. Incoming Bot text is handled in a fresh guest session
without the owner's history, account approvals or Routine commands.
It can read public pages in an isolated Playwright context. It cannot
use the manual profile if Playwright is unavailable. Only plain text
is supported. Routines can continue while Koru is closed.
Bot messaging still depends on the Windows Agent.

**Move local** stops the VM after active work completes. The VM keeps
its own files and schedule definitions. Enabled cloud Routines resume
on the next move. The Windows Agent retains the main chat ledger. Local
files, tools, workspace grants and existing Routines do not migrate.
This preview relies on the local host, its background operator and WSL.
