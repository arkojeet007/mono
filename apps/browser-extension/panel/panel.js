// SPDX-License-Identifier: MPL-2.0

// The Koru panel's page (TECHNICAL §9; design/Panel.dc.html). It holds no
// words and no state of its own: the background sends the rows, worded, over
// a port named `koru-panel`, again whenever a record changes, and this page
// draws them. A row that changes keeps its place and its focus (Q12). The
// port closing is how the background learns the panel has closed.
//
// Opened by a click on a button that wears the needs-you mark
// (`?from=mark`), it also offers **Save this page**, since that click saved
// nothing (EXPERIENCE "The mark on the button").

'use strict';

(function () {
  var SVG = 'http://www.w3.org/2000/svg';
  var ICONS = {
    needs_you:
      '<rect x="2" y="2" width="14" height="14" rx="3.5" fill="var(--notice)"/>' +
      '<path d="M9 5.2v4.6" stroke="#FFFFFF" stroke-width="1.9" stroke-linecap="round"/>' +
      '<circle cx="9" cy="12.6" r="1.1" fill="#FFFFFF"/>',
    progress:
      '<g fill="none" stroke-width="1.8" stroke-linecap="round"><circle cx="9" cy="9" r="7" stroke="var(--ring)"/>' +
      '<path d="M9 2a7 7 0 0 1 7 7" stroke="var(--dim)"/></g>',
    saved:
      '<g fill="none" stroke="var(--accent)" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">' +
      '<circle cx="9" cy="9" r="7"/><path d="M5.8 9.3l2.2 2.2 4.3-4.8"/></g>',
    missing:
      '<circle cx="9" cy="9" r="7" fill="none" stroke="var(--notice)" stroke-width="1.8"/>' +
      '<path d="M9 2a7 7 0 0 0 0 14z" fill="var(--notice)"/>',
    info:
      '<g fill="none" stroke="var(--text)" stroke-width="1.7" stroke-linecap="round"><circle cx="9" cy="9" r="7"/>' +
      '<path d="M9 8.2v4.4"/></g><circle cx="9" cy="5.6" r="0.6" fill="var(--text)"/>',
  };
  ICONS.link = ICONS.saved;

  var fromMark = new URLSearchParams(location.search).get('from') === 'mark';
  var port = chrome.runtime.connect({ name: 'koru-panel' });
  var title = document.getElementById('title');
  var list = document.getElementById('rows');
  var empty = document.getElementById('empty');
  var front = document.getElementById('front');
  var saveFront = document.getElementById('save-front');
  var news = document.getElementById('news');
  var question = document.getElementById('question');
  var questionHeading = document.getElementById('question-heading');
  var questionAsk = document.getElementById('question-ask');
  var questionPages = document.getElementById('question-pages');
  var questionSave = document.getElementById('question-save');
  var questionDiscard = document.getElementById('question-discard');
  /** The question on screen: its id goes back with the answer, so only it is answered. */
  var asked = null;
  /** What each row said last, so a change is announced once. */
  var said = new Map();

  function icon(tone) {
    var svg = document.createElementNS(SVG, 'svg');
    svg.setAttribute('aria-hidden', 'true');
    svg.setAttribute('viewBox', '0 0 18 18');
    svg.innerHTML = ICONS[tone] || ICONS.info;
    return svg;
  }

  /** The question over pages with no place to go yet (panel use 2, D14). */
  function drawQuestion(q) {
    var was = asked;
    asked = q ? q.id : null;
    question.hidden = !q;
    if (!q) return was !== null;
    questionHeading.textContent = q.heading;
    questionAsk.textContent = q.ask;
    questionSave.textContent = q.save;
    questionDiscard.textContent = q.discard;
    questionPages.replaceChildren();
    q.pages.forEach(function (page) {
      var item = document.createElement('li');
      var name = document.createElement('div');
      name.className = 'name';
      name.textContent = page.title;
      item.appendChild(name);
      var line = document.createElement('div');
      line.className = 'line';
      line.textContent = page.line;
      item.appendChild(line);
      questionPages.appendChild(item);
    });
    if (was !== q.id) {
      questionSave.disabled = false;
      questionDiscard.disabled = false;
      news.textContent = q.heading + '. ' + q.ask;
    }
    return false;
  }

  function answer(choice) {
    return function (event) {
      if (!event.isTrusted || asked === null) return;
      questionSave.disabled = true;
      questionDiscard.disabled = true;
      port.postMessage({ type: 'answer', question: asked, choice: choice });
    };
  }
  questionSave.addEventListener('click', answer('save'));
  questionDiscard.addEventListener('click', answer('discard'));

  function draw(message) {
    var panel = message.panel;
    document.documentElement.lang = panel.lang;
    document.documentElement.dir = panel.dir;
    title.textContent = panel.title;
    empty.textContent = panel.empty;
    saveFront.textContent = panel.saveThis;
    front.hidden = !fromMark;

    // Focus stays on the same button of the same row across a redraw.
    var focused = document.activeElement;
    var keep = focused && focused.dataset ? focused.dataset.key : null;
    var changed = [];
    list.replaceChildren();
    message.rows.forEach(function (row) {
      var item = document.createElement('li');
      item.appendChild(icon(row.tone));
      var text = document.createElement('div');
      text.className = 'text';
      var name = document.createElement('div');
      name.className = 'name';
      name.textContent = row.title;
      text.appendChild(name);
      var line = document.createElement('div');
      line.className = 'line';
      line.textContent = row.line;
      text.appendChild(line);
      row.reasons.forEach(function (reason) {
        var r = document.createElement('div');
        r.className = 'reason';
        r.textContent = reason;
        text.appendChild(r);
      });
      if (row.notice) {
        var notice = document.createElement('div');
        notice.className = 'notice';
        notice.textContent = row.notice;
        text.appendChild(notice);
      }
      if (row.actions.length > 0) {
        var actions = document.createElement('div');
        actions.className = 'actions';
        row.actions.forEach(function (item) {
          var button = document.createElement('button');
          button.type = 'button';
          button.textContent = item.label;
          button.dataset.key = row.clip_id + ':' + item.action;
          button.addEventListener('click', function (event) {
            if (!event.isTrusted) return;
            actions.querySelectorAll('button').forEach(function (b) {
              b.disabled = true;
            });
            port.postMessage({ type: 'press', clip_id: row.clip_id, action: item.action });
          });
          actions.appendChild(button);
        });
        text.appendChild(actions);
      }
      item.appendChild(text);
      list.appendChild(item);
      var now = row.line + (row.notice ? ' ' + row.notice : '');
      if (said.has(row.clip_id) && said.get(row.clip_id) !== now) changed.push(row.title + ': ' + now);
      said.set(row.clip_id, now);
    });
    drawQuestion(message.question || null);
    // The question alone is the panel's use 2: no list title, no empty sentence.
    var questionOnly = Boolean(message.question) && message.rows.length === 0;
    title.hidden = questionOnly;
    empty.hidden = message.rows.length > 0 || questionOnly;
    if (keep) {
      var again = list.querySelector('[data-key="' + CSS.escape(keep) + '"]');
      if (again && !again.disabled) again.focus();
    }
    if (changed.length > 0) news.textContent = changed.join('. ');
  }

  port.onMessage.addListener(function (message) {
    if (message && message.type === 'rows') draw(message);
  });
  saveFront.addEventListener('click', function (event) {
    if (!event.isTrusted) return;
    port.postMessage({ type: 'save-front' });
    window.close();
  });
})();
