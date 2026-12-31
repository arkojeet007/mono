// SPDX-License-Identifier: MPL-2.0

// The messages of web-clip-v1 (contracts/web-clip-v1.md §4 to §7): builders
// for what the extension sends and validators for both directions. Unknown
// fields are ignored; an unknown type, or a field the contract does not allow,
// is `protocol`.

import { LIMITS, PROTOCOL } from './framing.mjs';

const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;
const BROWSERS = new Set(['chrome', 'edge', 'firefox', 'safari']);
const PURPOSES = new Set(['save', 'open', 'undo']);
const KINDS = new Set(['article', 'link']);
const DIRS = new Set(['ltr', 'rtl', 'auto']);
const PARTS = new Set(['markdown', 'picture_list', 'picture']);
const CODES = new Set([
  'needs_setup',
  'koru_unavailable',
  'refused',
  'workspace_gone',
  'clip_gone',
  'write_failed',
  'unconfirmed',
  'too_large',
  'other_store',
  'protocol',
]);
const REASONS = new Set(['pictures', 'text', 'still_loading', 'closed_early']);
const ANSWERS = new Set(['saved', 'gone', 'never', 'absent', 'elsewhere']);
const CLIP_GONE_CAUSES = new Set(['trash', 'removed']);
const WRITE_CAUSES = new Set(['disk_full', 'read_only', 'store']);

const isObject = (v) => typeof v === 'object' && v !== null && !Array.isArray(v);
const isString = (v) => typeof v === 'string';
const isBool = (v) => typeof v === 'boolean';
const isCount = (v) => Number.isInteger(v) && v >= 0;
const isUuid = (v) => isString(v) && UUID.test(v);
const isWorkspace = (v) => isObject(v) && isUuid(v.id) && isString(v.name);
const optional = (v, check) => v === undefined || check(v);

export const isClipId = isUuid;

// ---- Builders: what the extension sends -------------------------------------

/** Copies only the fields that are present: absent facts stay absent. */
function present(fields) {
  const out = {};
  for (const [key, value] of Object.entries(fields)) if (value !== undefined) out[key] = value;
  return out;
}

export function buildHello({
  extensionVersion,
  browser,
  purpose,
  clipId,
  workspaceId,
  koruStore,
  recheck = [],
}) {
  return present({
    type: 'hello',
    protocol: PROTOCOL,
    extension_version: extensionVersion,
    browser,
    purpose,
    clip_id: clipId,
    workspace_id: workspaceId,
    koru_store: koruStore,
    recheck: recheck.map((r) => ({
      clip_id: r.clipId,
      workspace_id: r.workspaceId,
      koru_store: r.koruStore,
    })),
  });
}

export function buildBegin({
  clipId,
  workspaceId,
  clickedAt,
  kind,
  url,
  title,
  siteName,
  author,
  published,
  lang,
  dir,
  stillLoading,
  textCut,
  pictureCount,
}) {
  return present({
    type: 'begin',
    clip_id: clipId,
    workspace_id: workspaceId,
    clicked_at: clickedAt,
    kind,
    url,
    title,
    site_name: siteName,
    author,
    published,
    lang,
    dir,
    still_loading: stillLoading,
    text_cut: textCut,
    picture_count: pictureCount,
  });
}

export function buildCommit({ clipId, sent = [], leftOut = [], closedEarly = false }) {
  return { type: 'commit', clip_id: clipId, sent, left_out: leftOut, closed_early: closedEarly };
}

export function buildCancel({ clipId }) {
  return { type: 'cancel', clip_id: clipId };
}

// ---- Validators ---------------------------------------------------------------

const ok = (message) => ({ ok: true, message });
const refuse = (why) => ({ ok: false, code: 'protocol', why });

function checkRecheckEntry(r) {
  return isObject(r) && isUuid(r.clip_id) && isUuid(r.workspace_id) && isString(r.koru_store);
}

const FROM_EXTENSION = {
  hello(m) {
    if (!Number.isInteger(m.protocol) || m.protocol < 1) return 'protocol';
    if (!isString(m.extension_version)) return 'extension_version';
    if (!BROWSERS.has(m.browser)) return 'browser';
    if (!optional(m.purpose, (p) => PURPOSES.has(p))) return 'purpose';
    if (!isUuid(m.clip_id)) return 'clip_id';
    if (!optional(m.workspace_id, isUuid)) return 'workspace_id';
    if (!optional(m.koru_store, isString)) return 'koru_store';
    if (!optional(m.recheck, Array.isArray)) return 'recheck';
    const recheck = m.recheck ?? [];
    if (recheck.length > LIMITS.maxRecheck) return 'more than 20 recheck entries';
    if (!recheck.every(checkRecheckEntry)) return 'recheck entry';
    return null;
  },
  begin(m) {
    if (!isUuid(m.clip_id)) return 'clip_id';
    if (!isUuid(m.workspace_id)) return 'workspace_id';
    if (!isCount(m.clicked_at)) return 'clicked_at';
    if (!KINDS.has(m.kind)) return 'kind';
    if (!isString(m.url) || !isString(m.title)) return 'url or title';
    for (const fact of ['site_name', 'author', 'published']) {
      if (!optional(m[fact], isString)) return fact;
    }
    if (!isString(m.lang)) return 'lang';
    if (!DIRS.has(m.dir)) return 'dir';
    if (!isBool(m.still_loading) || !isBool(m.text_cut)) return 'still_loading or text_cut';
    if (!isCount(m.picture_count)) return 'picture_count';
    return null;
  },
  chunk(m) {
    if (!isUuid(m.clip_id)) return 'clip_id';
    if (!PARTS.has(m.part)) return 'part';
    if (m.part === 'picture' ? !isCount(m.index) : m.index !== undefined) return 'index';
    if (!isCount(m.seq)) return 'seq';
    if (!isString(m.data)) return 'data';
    if (!isBool(m.last)) return 'last';
    return null;
  },
  commit(m) {
    if (!isUuid(m.clip_id)) return 'clip_id';
    if (!Array.isArray(m.sent) || !m.sent.every(isCount)) return 'sent';
    if (!Array.isArray(m.left_out) || !m.left_out.every(isCount)) return 'left_out';
    if (!isBool(m.closed_early)) return 'closed_early';
    return null;
  },
  cancel(m) {
    return isUuid(m.clip_id) ? null : 'clip_id';
  },
};

function checkRechecked(r) {
  if (!isObject(r) || !isUuid(r.clip_id) || !ANSWERS.has(r.answer)) return false;
  return r.answer !== 'saved' || isWorkspace(r.workspace);
}

function checkMissing(r) {
  return isObject(r) && REASONS.has(r.reason) && optional(r.count, isCount);
}

const FROM_HELPER = {
  ready(m) {
    if (!Number.isInteger(m.protocol) || m.protocol < 1) return 'protocol';
    if (!isString(m.koru_version)) return 'koru_version';
    if (m.state !== 'ready' && m.state !== 'needs_setup') return 'state';
    if (!isString(m.koru_store)) return 'koru_store';
    if (m.state === 'ready') {
      if (!isWorkspace(m.workspace)) return 'workspace';
      // Present when Koru chose the workspace; absent when `hello` named it,
      // on a try of a clip whose destination was fixed before (D14). A first
      // save's `ready` without it fixes no destination: the panel asks.
      if (!optional(m.settled_for_ms, isCount)) return 'settled_for_ms';
    }
    if (!optional(m.rechecked, (r) => Array.isArray(r) && r.every(checkRechecked))) {
      return 'rechecked';
    }
    return null;
  },
  progress(m) {
    if (!isUuid(m.clip_id)) return 'clip_id';
    return isCount(m.done) && isCount(m.total) ? null : 'done or total';
  },
  saved(m) {
    if (!isUuid(m.clip_id)) return 'clip_id';
    if (!isWorkspace(m.workspace)) return 'workspace';
    if (!optional(m.pictures_kept, isCount) || !optional(m.pictures_total, isCount)) {
      return 'pictures_kept or pictures_total';
    }
    if (!optional(m.missing, (r) => Array.isArray(r) && r.every(checkMissing))) return 'missing';
    if (!optional(m.replayed, isBool)) return 'replayed';
    return null;
  },
  cancelled(m) {
    if (!isUuid(m.clip_id)) return 'clip_id';
    return optional(m.final, isBool) ? null : 'final';
  },
  opened(m) {
    return isUuid(m.clip_id) ? null : 'clip_id';
  },
  undone(m) {
    return isUuid(m.clip_id) ? null : 'clip_id';
  },
  error(m) {
    if (!optional(m.clip_id, isUuid)) return 'clip_id';
    if (!CODES.has(m.code)) return 'code';
    if (m.code === 'clip_gone' && !optional(m.cause, (c) => CLIP_GONE_CAUSES.has(c))) return 'cause';
    if (m.code === 'write_failed' && !optional(m.cause, (c) => WRITE_CAUSES.has(c))) return 'cause';
    if (m.code === 'workspace_gone' && !optional(m.front, isWorkspace)) return 'front';
    return null;
  },
};

function validate(table, message) {
  if (!isObject(message) || !isString(message.type)) return refuse('not a message');
  const check = Object.hasOwn(table, message.type) ? table[message.type] : null;
  if (!check) return refuse(`unknown type ${message.type}`);
  const wrong = check(message);
  return wrong === null ? ok(message) : refuse(wrong);
}

/** A message the extension sends, as the helper reads it. */
export function validateFromExtension(message) {
  return validate(FROM_EXTENSION, message);
}

/** A message from the helper. */
export function validateFromHelper(message) {
  return validate(FROM_HELPER, message);
}
