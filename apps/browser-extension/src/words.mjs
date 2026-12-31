// SPDX-License-Identifier: MPL-2.0

// What the person reads, from a record (EXPERIENCE "Saving a page", "What
// Saved means", "When it goes wrong"; design/Confirmation.dc.html). The helper
// answers with codes and numbers; the extension words them here, through the
// browser's `getMessage` and _locales/. No browser API is touched directly, so
// Node tests it with the English messages file.
//
// A view is what page/confirmation.js draws:
//   { tone, title, reasons: string[], detail: string | null, settled, lang, dir }
// `tone` picks the icon: progress, saved, missing, link, not_saved, needs_you.
// `settled` views go away by themselves after a few seconds.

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

  /** "in Personal · 2,400 words · 6 pictures": where, and what was kept. */
  const keptLine = (record) => {
    const parts = [];
    const workspace = record.result?.workspace?.name ?? record.destination?.workspace_name;
    if (workspace) parts.push(t('detail_in_workspace', [workspace]));
    if (record.summary?.kind === 'article' && Number.isInteger(record.words)) {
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

  return {
    t,

    /** At the click, and while the page is read and sent. */
    saving() {
      return view('progress', t('confirmation_saving'), { settled: false });
    },

    /** What a record that has an answer says; null for a state with nothing to say yet. */
    forRecord(record) {
      switch (record.state) {
        case 'finished':
          switch (record.outcome) {
            case 'saved':
              return view('saved', t('confirmation_saved'), { detail: keptLine(record) });
            case 'saved_missing':
              return view('missing', t('confirmation_saved_missing'), {
                reasons: reasonLines(record),
                detail: keptLine(record),
              });
            case 'saved_link':
              return view('link', t('confirmation_saved_link'), {
                detail: t('confirmation_no_article'),
              });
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
          return view('not_saved', t('not_saved'), {
            detail: record.cause === 'disk_full' ? t('not_saved_disk_full') : null,
          });
        case 'unconfirmed':
          return view('needs_you', t('unconfirmed'));
        default:
          return null;
      }
    },
  };
}
