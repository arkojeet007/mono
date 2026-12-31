// SPDX-License-Identifier: MPL-2.0

// What the person reads, from a record (EXPERIENCE "Saving a page", "What
// Saved means", "When it goes wrong"; design/Confirmation.dc.html). The helper
// answers with codes and numbers; the extension words them here, through the
// browser's `getMessage` and _locales/. No browser API is touched directly, so
// Node tests it with the English messages file.
//
// A view is what page/confirmation.js draws:
//   { tone, title, reasons: string[], detail: string | null, settled, lang, dir,
//     clip_id?, actions?: [{ action, label }], notice? }
// `tone` picks the icon: progress, saved, missing, link, not_saved, needs_you,
// info. `settled` views go away by themselves after a few seconds. A saved
// view carries its clip and **Open in Koru** and **Undo** (act.mjs); the
// saving view carries its clip and **Cancel** (save.mjs, D25).

export function makeWords(getMessage, { locale = 'en', dir = 'ltr' } = {}) {
  const numbers = new Intl.NumberFormat(locale);
  const plurals = new Intl.PluralRules(locale);

  const t = (key, substitutions) => getMessage(key, substitutions);

  /** A counted phrase: `<key>_<plural category>`, else `<key>_other`. */
  const counted = (key, count, substitutions) => {
    const category = plurals.select(count);
    return t(`${key}_${category}`, substitutions) || t(`${key}_other`, substitutions);
  };

  const view = (tone, title, { reasons = [], detail = null, settled = true } = {}) => ({
    tone,
    title,
    reasons,
    detail,
    settled,
    lang: locale,
    dir,
  });

  /** A saved view, with the two actions on its clip (design/Confirmation.dc.html). */
  const saved = (record, tone, title, options) => ({
    ...view(tone, title, options),
    clip_id: record.clip_id,
    actions: [
      { action: 'open', label: t('action_open') },
      { action: 'undo', label: t('action_undo') },
    ],
  });

  /** "in Personal · 2,400 words · 6 pictures": where, and what was kept. */
  const keptLine = (record) => {
    const parts = [];
    const workspace = record.result?.workspace?.name ?? record.destination?.workspace_name;
    if (workspace) parts.push(t('detail_in_workspace', [workspace]));
    // A cut text's count is not the page's: the line leaves it out (the
    // design's state 4, "in Personal · 6 pictures").
    const textCut = record.summary?.text_cut === true || record.text_cut === true;
    if (record.summary?.kind === 'article' && Number.isInteger(record.words) && !textCut) {
      parts.push(counted('detail_words', record.words, [numbers.format(record.words)]));
    }
    const kept = record.result?.pictures_kept;
    if (Number.isInteger(kept) && kept > 0) {
      parts.push(counted('detail_pictures', kept, [numbers.format(kept)]));
    }
    return parts.length > 0 ? parts.join(t('detail_separator')) : null;
  };

  /** One sentence for each reason `saved` gave (contract §6). */
  const reasonLines = (record) => {
    const lines = [];
    for (const missing of record.result?.missing ?? []) {
      if (missing.reason === 'pictures') {
        const count = missing.count ?? 0;
        const total = record.result.pictures_total ?? record.summary?.pictures_total ?? count;
        lines.push(
          counted('missing_pictures', total, [numbers.format(count), numbers.format(total)]),
        );
      } else if (missing.reason === 'text') {
        lines.push(t('missing_text'));
      } else if (missing.reason === 'still_loading') {
        lines.push(t('missing_still_loading'));
      } else if (missing.reason === 'closed_early') {
        lines.push(t('missing_closed_early'));
      }
    }
    return lines;
  };

  /** "Web clips in Personal": where a row's page went or is going. */
  const whereLine = (record) => {
    const workspace = record.result?.workspace?.name ?? record.destination?.workspace_name;
    return workspace ? t('row_in_web_clips', [workspace]) : null;
  };
  const withWhere = (record, said) => {
    const where = whereLine(record);
    return where ? `${where}${t('detail_separator')}${said}` : said;
  };

  return {
    t,

    /**
     * A row of the Koru panel's Recent saves (design/Panel.dc.html, "Recent
     * saves · a save Koru has not answered"): `{ clip_id, title, line,
     * reasons, actions }`. Null for a record slice 1 does not list.
     */
    row(record) {
      const base = { clip_id: record.clip_id, title: record.title || record.url, reasons: [] };
      const open = { action: 'open', label: t('action_open') };
      const undo = { action: 'undo', label: t('action_undo') };
      switch (record.state) {
        case 'unconfirmed':
          return {
            ...base,
            tone: 'needs_you',
            line: withWhere(record, t('unconfirmed')),
            actions: [
              { action: 'retry', label: t('action_retry') },
              { action: 'cancel', label: t('action_cancel') },
            ],
          };
        case 'cancelling':
          // No actions until Koru can be reached (the design's second row).
          return { ...base, tone: 'progress', line: t('cancelling'), actions: [] };
        case 'failed_kept':
        case 'waiting':
          // Not saved, and the browser still holds the page (the design's
          // Recent saves). A waiting page is listed this way only while Koru
          // cannot be asked where it goes; otherwise the panel's question
          // holds it (`question`).
          return {
            ...base,
            tone: 'needs_you',
            line: withWhere(record, t('row_not_saved_kept')),
            actions: [
              { action: 'retry', label: t('action_retry') },
              { action: 'cancel', label: t('action_cancel') },
            ],
          };
        case 'sending':
          // Sent after the person answered the panel's question.
          return { ...base, tone: 'progress', line: withWhere(record, t('confirmation_saving')), actions: [] };
        case 'finished':
          switch (record.outcome) {
            case 'saved':
              return { ...base, tone: 'saved', line: withWhere(record, t('row_saved')), actions: [open, undo] };
            case 'saved_missing':
              return {
                ...base,
                tone: 'missing',
                line: withWhere(record, t('confirmation_saved_missing')),
                reasons: reasonLines(record),
                actions: [open, undo],
              };
            case 'saved_link':
              return {
                ...base,
                tone: 'link',
                line: withWhere(record, t('confirmation_saved_link')),
                actions: [open, undo],
              };
            case 'clip_gone':
              return {
                ...base,
                tone: 'info',
                line: record.cause === 'trash' ? t('clip_in_trash') : t('clip_removed'),
                actions: [],
              };
            default:
              return null;
          }
        default:
          return null;
      }
    },

    /** A row after Open in Koru or Undo was pressed on it (act.mjs's outcome). */
    rowAfter(row, outcome) {
      if (outcome.outcome === 'undone') {
        return { ...row, tone: 'info', line: t('moved_to_trash'), reasons: [], actions: [] };
      }
      if (outcome.outcome === 'gone') {
        const line = outcome.cause === 'trash' ? t('clip_in_trash') : t('clip_removed');
        return { ...row, tone: 'info', line, reasons: [], actions: [] };
      }
      if (outcome.outcome === 'nothing') return { ...row, notice: t('action_not_done') };
      return row;
    },

    /**
     * The panel's question over pages kept with no destination (D14; design/
     * Panel.dc.html, "2 · What needs the person"): the workspace Koru has in
     * front now is named, and nothing is sent until the person answers.
     * `records` are the pages it asks about, `workspaceName` the one it names.
     */
    question(records, workspaceName) {
      const n = records.length;
      return {
        heading: counted('question_waiting', n, [numbers.format(n)]),
        ask: counted('question_save', n, [workspaceName]),
        save: counted('action_save', n),
        discard: t('action_discard'),
        pages: records.map((record) => {
          let host = '';
          try {
            host = new URL(record.url).hostname;
          } catch {
            // No address the browser can read: the line has no site.
          }
          return {
            clip_id: record.clip_id,
            title: record.title || record.url,
            line: host ? t('kept_on_computer', [host]) : t('kept_on_computer_only'),
          };
        }),
      };
    },

    /** The panel's own words (design/Panel.dc.html). */
    panel() {
      return {
        title: t('recent_saves'),
        empty: t('panel_empty'),
        saveThis: t('panel_save_this'),
        lang: locale,
        dir,
      };
    },

    /** The button's title: the needs-you mark in words, or the plain title. */
    buttonTitle(needsYou) {
      if (needsYou > 0) return counted('mark_needs_you', needsYou, [numbers.format(needsYou)]);
      return t('action_title');
    },

    /**
     * At the click, and while the page is read and sent: **Cancel** stops it
     * (D25; design/Confirmation.dc.html, "While saving"). Without a clip,
     * the view has no button.
     */
    saving(clipId) {
      const shown = view('progress', t('confirmation_saving'), { settled: false });
      if (!clipId) return shown;
      return { ...shown, clip_id: clipId, actions: [{ action: 'cancel', label: t('action_cancel') }] };
    },

    /**
     * The same view once Koru confirmed Undo: its Undo goes away (S3), and
     * Open in Koru with it, since the record that names the clip is gone
     * (D11) and the clip is in Trash.
     */
    afterUndo() {
      return view('info', t('moved_to_trash'));
    },

    /**
     * Open in Koru or Undo could not be done, and nothing is known to have
     * been done: the view as it was, with one sentence above its buttons.
     */
    notDone(shown) {
      if (!shown) return null;
      return { ...shown, notice: t('action_not_done') };
    },

    /** Open in Koru or Undo on a clip deleted in Koru since (D13). */
    gone(cause) {
      return view('info', cause === 'trash' ? t('clip_in_trash') : t('clip_removed'));
    },

    /** What a record that has an answer says; null for a state with nothing to say yet. */
    forRecord(record) {
      switch (record.state) {
        case 'finished':
          switch (record.outcome) {
            case 'saved':
              return saved(record, 'saved', t('confirmation_saved'), { detail: keptLine(record) });
            case 'saved_missing':
              return saved(record, 'missing', t('confirmation_saved_missing'), {
                reasons: reasonLines(record),
                detail: keptLine(record),
              });
            case 'saved_link':
              return saved(record, 'link', t('confirmation_saved_link'), {
                detail: t('confirmation_no_article'),
              });
            case 'clip_gone':
              return view('info', record.cause === 'trash' ? t('clip_in_trash') : t('clip_removed'));
            case 'not_saved_nothing_kept':
              if (record.reason === 'not_on_computer') {
                return view('not_saved', t('not_on_computer'), {
                  detail: t('not_on_computer_detail'),
                });
              }
              return view('not_saved', t('not_saved'));
            default:
              return null;
          }
        case 'waiting':
          if (record.reason === 'needs_setup') {
            return view('needs_you', t('not_set_up'), { detail: t('not_set_up_detail') });
          }
          return null;
        case 'failed_kept':
          // *Not saved*, and **Try again** (EXPERIENCE, "When it goes wrong").
          // A page that never had a destination is asked about first (D14).
          return {
            ...view('not_saved', t('not_saved'), {
              detail: record.cause === 'disk_full' ? t('not_saved_disk_full') : null,
            }),
            clip_id: record.clip_id,
            actions: [{ action: 'retry', label: t('action_retry') }],
          };
        case 'unconfirmed':
          // Never *Not saved* while Koru may have it (D18).
          return {
            ...view('needs_you', t('unconfirmed')),
            clip_id: record.clip_id,
            actions: [
              { action: 'retry', label: t('action_retry') },
              { action: 'cancel', label: t('action_cancel') },
            ],
          };
        case 'cancelling':
          // Cancel went unanswered after `commit`: Koru may have the clip.
          // No buttons, and it fades; the panel's row carries the state from
          // here (the user's answer to Increment 9's question).
          return view('progress', t('cancelling'));
        default:
          return null;
      }
    },
  };
}
