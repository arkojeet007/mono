# <a href="https://www.koru.do/en#demo"><picture><source media="(prefers-reduced-motion: no-preference)" srcset="https://static.koru.do/web/koru-readme-hero-0d4908ec.gif"><img src=".github/readme/hero.webp" width="100%" alt="Koru - One space for you and your AI. Follow the Atlas launch from a brief and tasks to trail photos, AI chat, and a draft email from Remy."></picture></a>

<p align="center">
  <strong>Koru is a free, open-source workspace for notes, tasks, files, and AI.</strong><br>
  Write offline without an account. Bring the AI tools you already use.
</p>

<p align="center">
  <a href="https://www.koru.do/en/download"><strong>Download</strong></a> ·
  <a href="guide/user/USERGUIDE.md">Guide</a> ·
  <a href="#build-and-run-from-a-fresh-clone">Build</a> ·
  <a href="CONTRIBUTING.md">Contribute</a>
</p>

<table>
  <tr>
    <td width="50%" valign="top">
      <img src=".github/readme/bots.webp" width="100%" alt="Remy drafts a launch email about using Atlas maps without a signal">
      <p><strong><a href="guide/user/USERGUIDE.md#bot-conversations">Bots</a></strong><br>
      Ask a Bot to draft an email from your brief.</p>
    </td>
    <td width="50%" valign="top">
      <img src=".github/readme/tasks.webp" width="100%" alt="Atlas launch checklist with two tasks complete and three still open">
      <p><strong><a href="guide/user/USERGUIDE.md#the-tasks-rail">Tasks</a></strong><br>
      See what's due today across all your notes.</p>
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <img src=".github/readme/agents.webp" width="100%" alt="Claude Code reads the same Atlas checklist through Koru's MCP server">
      <p><strong><a href="guide/user/CLAUDE_MCP.md#claude-code-codex-and-gemini">MCP</a></strong><br>
      Let Claude Code or Codex check your task list.</p>
    </td>
    <td width="50%" valign="top">
      <img src=".github/readme/files.webp" width="100%" alt="Claude suggests the lake photo because the open sky leaves room for a headline">
      <p><strong><a href="guide/user/USERGUIDE.md#chatting-with-a-local-agent">AI Chats</a></strong><br>
      Ask which photo leaves room for a headline.</p>
    </td>
  </tr>
</table>

<!-- Trail photos in the AI Chat example by Emma Swoboda (https://unsplash.com/photos/Ft5VcZPYRmo)
     and Karsten Winegeart (https://unsplash.com/photos/P-MC3Ojc7B0) via Unsplash. -->

## Get started

[Download the stable release](https://github.com/koruworks/mono/releases/latest)
for Windows, macOS, or Linux. To try the latest changes, use the
[nightly build](https://github.com/koruworks/mono/releases/tag/nightly).

- **Bring your notes.** [Import](guide/user/USERGUIDE.md#importing-content)
  from Evernote, OneNote, Notion, Google Docs, Markdown, or TextBundle.
  Export your documents as Markdown or TextBundle anytime.
- **Write or dictate.** Add tables, images, checklists, and diagrams to a
  [document](guide/user/USERGUIDE.md#documents). [Koru Voice](guide/user/USERGUIDE.md#dictating)
  turns speech into text on your device.
- **Choose how to sync.** Keep your work on one device, sync directly between
  linked devices, or sign in to [Koru Cloud](guide/user/USERGUIDE.md#koru-cloud).
  You can read and edit offline. Online AI services still need a connection.
- **Connect your AI.** Koru's built-in Model Context Protocol (MCP) server
  lets an agent read and edit your workspace. See the guides for
  [Claude](guide/user/CLAUDE_MCP.md), [ChatGPT and Codex](guide/user/CHATGPT_MCP.md),
  and [Ollama](guide/user/OLLAMA_LOCAL_MCP.md).
- **Set up a weekly review.** Ask a Bot to check your open tasks every Friday
  and flag anything overdue. Manage the schedule in
  [Routines](guide/user/USERGUIDE.md#a-bots-routines).

<details>
<summary><strong>Platform support and experimental features</strong></summary>

| Platform | Availability |
| --- | --- |
| Windows (x86-64) | Signed installer or portable ZIP |
| macOS (Apple silicon, 13.4+) | Signed and notarized disk image |
| Linux (x86-64, glibc 2.35+) | Tarball for X11 or XWayland. Voice input is unavailable on Linux. |
| [Android](apps/android/README.md) and [iOS](apps/ios/README.md) | In development, no public release yet |

Koru is pre-1.0. Tasks, AI Chat, and agent sessions are on by default.
Some features vary by platform and build. See the
[feature flags](guide/contributing/FEATURE-FLAGS.md) and
[roadmap](https://www.koru.do/en/roadmap).

</details>

## Build and run from a fresh clone

Install [Rust via rustup](https://rustup.rs), Python 3, and curl. Windows also
needs the MSVC build tools. Koru requires a GPU with DX12, Vulkan, or Metal.
The repository [pins the Rust toolchain](rust-toolchain.toml) and declares
its minimum supported Rust version in [Cargo.toml](Cargo.toml).
Setup installs the required `sccache` compiler wrapper,
fetches fonts and patched dependencies, and reports any missing prerequisites.

```sh
git clone https://github.com/koruworks/mono.git koru
cd koru
```

**Windows**

```bat
koru.bat setup
koru.bat run
```

**macOS and Linux**

```sh
./koru.sh setup
./koru.sh run
```

Use `run-all` to start the app with the agent host. See
[Voice and agents](#voice-and-agents-need-cmake-and-libclang) for the extra
build tools. A local build works without a Koru Cloud account or configuration.

<details>
<summary><strong>Setup options, dependencies, and isolated development roots</strong></summary>

The first build can take several minutes. Setup configures the compiler
cache and job count in user environment variables on Windows or in a marked
block in your shell profile on macOS and Linux. Run `setup --check` to inspect
the configuration without changing it. You can rerun `setup` to retry failed
steps.

- `setup --defender-exclusions` is optional on Windows. It requests elevation
  and skips Defender scanning for the checkout, worktrees, Cargo dependency
  sources, and compiler cache. Only use it with trusted code. Run
  `scripts\setup\defender-exclusions.ps1 -Remove` to reverse it.
- `setup --agent-skills` installs [Koru's coding agent skills](https://github.com/koruworks/skills)
  and a Git hook for new worktrees. It requires Node.js. Set
  `DISABLE_TELEMETRY=1` to disable the skills CLI's anonymous install telemetry.
  Run `sh .agents/check-skills.sh` to check for updates and
  `sh scripts/setup/setup-skills.sh --update` to install them.

The launchers fetch the fonts and [patched crates](third-party/README.md).
**Before running Cargo directly**, run setup or fetch the crates with
`scripts\setup\fetch-third-party.ps1` or `bash scripts/setup/fetch-third-party.sh`.
Tests also need the bundled fonts. Use `koru.bat fonts` or `./koru.sh fonts`
to fetch them separately.

### Isolated development roots

Use `root` to build and start Koru, the agent host, and the MCP bridge with
separate data. The default is `KORU_ROOT` or `.dev-data/root-mode` in this
checkout. Add `--mcp` to register the bridge with agent CLIs on your PATH.

```bat
koru.bat root --mcp
koru.bat root "D:\Koru test" --mcp
koru.bat root-open "D:\Koru test"
koru.bat root-stop "D:\Koru test"
```

```sh
./koru.sh root --mcp
./koru.sh root ~/koru-test --mcp
./koru.sh root-open ~/koru-test
./koru.sh root-stop ~/koru-test
```

Registrations use `koru_<branch>`, replacing punctuation with underscores.
See the [MCP guide](guide/user/CLAUDE_MCP.md#isolated-windows-development-stacks)
for reconnection and removal.

</details>

### Voice and agents need CMake and libclang

Install CMake and LLVM for the speech recognition libraries. On Windows, run

```bat
winget install Kitware.CMake LLVM.LLVM
koru.bat run-all
```

The launcher downloads and verifies the prebuilt
[sherpa-onnx](https://github.com/k2-fsa/sherpa-onnx) archive on first use
and compiles whisper.cpp from source. See [third-party licensing](licensing/README.md)
for the speech components included in a release.

### Tests, packages and phones

| Task | Windows | macOS and Linux |
| --- | --- | --- |
| Run the workspace tests | `koru.bat test` | `./koru.sh test` |
| Build an unsigned local package | `koru.bat dist-local beta` | `./koru.sh dist-local beta` |

The [contributor guides](guide/contributing/README.md) cover checks,
the [font comparison editor](apps/koru-font-test/README.md), and packaging.
For mobile builds, see the [Android](apps/android/README.md) and
[iOS](apps/ios/README.md) setup instructions.

## Inside Koru

A workspace stores documents, tasks, contacts, and images in a tree of typed
nodes. A task in a document and its entry in the Today list are two views of
the same node. Koru uses [Loro](https://loro.dev/) to merge changes made
offline and [iroh](https://iroh.computer/) for direct device sync.

The desktop app is written in Rust, with [Parley](https://github.com/linebender/parley)
for text layout, [Vello](https://github.com/linebender/vello) for GPU rendering,
and winit for windowing. The Swift and Kotlin apps use the same
[contracts](contracts/).

### Koru Cloud

This repository includes the Cloud client and wire contracts. Koru Works, Inc
runs the hosted service separately. To enable Cloud or Google Docs
import in your own build, supply your own configuration.
See [Cloud configuration](CONTRIBUTING.md#koru-cloud-running-without-one-or-with-your-own)
and [Google Docs setup](CONTRIBUTING.md#google-docs-import-supplying-your-own-google-registration).

### Usage telemetry is opt-in

Usage sharing is off by default on each device. You can change it in
**Settings → System → Privacy**. [Usage data](guide/user/USERGUIDE.md#usage-data)
covers feature use, performance, and device information. It excludes your
documents, their names, and what you type. See the [environment reference](reference/ENV.md)
for `KORU_TELEMETRY_ENABLED` and `KORU_TELEMETRY_BASE_URL`.

## Contributing

Start with [CONTRIBUTING.md](CONTRIBUTING.md) and the
[repository guide](AGENTS.md). For implementation details, see the
[public guides](guide/README.md), [API and wire schemas](reference/README.md),
and [MCP model and tools](crates/koru-mcp-server/MCP.md).
Report security issues through the [security policy](SECURITY.md).

Follow [@liechti_dev](https://x.com/liechti_dev) for project updates.

## License

Koru is free software under the [Mozilla Public License 2.0](LICENSE).
Contributions use the same license. See [licensing](licensing/README.md)
for third-party notices. The Koru name, logo, and icons are trademarks of
Koru Works, Inc and are covered separately by the [trademark policy](TRADEMARKS.md).
