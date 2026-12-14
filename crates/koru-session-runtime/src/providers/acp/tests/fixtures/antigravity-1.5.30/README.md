# Antigravity CLI 1.5.30 (`agy acp --stdio`) fixtures

Recorded 2026-12-13 on Windows x64 from `agy` 1.5.30 (`agy acp --stdio`).

- `version.txt` is the exact stdout of `agy --version`.
- `initialize.json` keeps the capabilities and `agentInfo` exactly as observed;
  the authentication methods use placeholders (the route calls none of them).
- `new-session.json` is the observed shape after a cached `agy login`:
  `model`, `thought_level` and `mode` select options (`default`, `accept-edits`,
  `auto`, `plan`) plus the legacy `modes`/`models` fields. The session id and
  model ids are replaced by placeholders.
- `auth-required.json` is the ACP `-32000` signed-out refusal of `session/new`.
