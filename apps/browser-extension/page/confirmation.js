// SPDX-License-Identifier: MPL-2.0

// The confirmation on the page (TECHNICAL §9, "The confirmation";
// EXPERIENCE "Saving a page", "Keyboard, screen readers and color";
// design/Confirmation.dc.html). A classic script injected by the background;
// it defines `koruConfirmation.show(view)` once per page, and the background
// calls that with each view src/words.mjs makes.
//
// - Drawn inside a closed shadow root, so the page's styles cannot reach it,
//   with its own background and fonts.
// - Its words are a live region (role status, polite): announced when it
//   appears and when it changes from Saving to its outcome. The buttons are
//   outside it, so they are not read as part of the news.
// - Follows the system's light or dark setting, and mirrors for a
//   right-to-left language.
// - Never takes focus. A saved view has **Open in Koru** and **Undo**, real
//   buttons in the page's tab order; pressing one asks the background
//   (src/act.mjs), and only a press the browser marks as the person's counts.
// - A settled view goes away by itself after a few seconds, never while the
//   pointer is over it or focus is in it.
// - While it says Saving…, it holds a port to the background doing the save.
//   If that background stops, the port drops and nothing will change these
//   words again: the confirmation closes, and a word to the extension starts
//   a new background, which finds the page kept and shows it through the
//   needs-you mark and the panel (src/unsettled.mjs, `recover`). A settled
//   view lets the port go, so a later drop changes nothing.
//
// It holds no words of its own: every word comes in the view.

var koruConfirmation =
  typeof koruConfirmation === 'object' && koruConfirmation
    ? koruConfirmation
    : (function () {
        'use strict';

        var SETTLED_FOR_MS = 6000;
        var SVG = 'http://www.w3.org/2000/svg';

        var CSS = [
          ':host { all: initial; }',
          '.card {',
          '  --surface: #FFFFFF; --border: #E0E0E0; --text: #191919; --dim: #6B6B6B;',
          '  --accent: #3B6BB5; --notice: #8A5A1E; --error: #C42B1C; --on-notice: #FFFFFF;',
          '  --on-accent: #FFFFFF;',
          '  box-sizing: border-box; width: 340px; max-width: calc(100vw - 32px);',
          '  background: var(--surface); color: var(--text);',
          '  border: 1px solid var(--border); border-radius: 10px;',
          '  box-shadow: 0 6px 18px rgba(0, 0, 0, 0.10);',
          '  padding: 14px 16px; display: flex; flex-direction: column; gap: 12px;',
          '  font-family: Inter, system-ui, -apple-system, "Segoe UI", sans-serif;',
          '  font-size: 13px; line-height: 18px; text-align: start;',
          '}',
          '.card[hidden] { display: none; }',
          '@media (prefers-color-scheme: dark) {',
          '  .card { --surface: #1E1E1E; --border: #333333; --text: #F5F5F5; --dim: #8A8A8A;',
          '    --accent: #6FA3D8; --notice: #E0B671; --on-notice: #121212; --on-accent: #121212;',
          '    box-shadow: 0 6px 18px rgba(0, 0, 0, 0.45); }',
          '}',
          '.head { display: flex; align-items: flex-start; gap: 10px; }',
          'svg { flex: none; margin-top: 1px; width: 18px; height: 18px; }',
          '.actions { display: flex; gap: 8px; padding-inline-start: 28px; }',
          '.actions[hidden] { display: none; }',
          'button { height: 32px; padding: 0 12px; border-radius: 6px; font: inherit;',
          '  font-size: 13px; line-height: 18px; font-weight: 500; cursor: pointer; }',
          'button.primary { border: 0; background: var(--accent); color: var(--on-accent); }',
          'button.secondary { border: 1px solid var(--border); background: var(--surface); color: var(--text); }',
          'button:focus-visible { outline: 2px solid var(--accent); outline-offset: 2px; }',
          'button[aria-disabled="true"] { opacity: 0.6; cursor: default; }',
          '.words { display: flex; flex-direction: column; gap: 2px; min-width: 0; }',
          '.title { font-size: 14px; line-height: 20px; font-weight: 600; }',
          '.reason { color: var(--text); }',
          '.detail { color: var(--dim); }',
          '.spin { transform-origin: 9px 9px; animation: spin 0.9s linear infinite; }',
          '@keyframes spin { to { transform: rotate(360deg); } }',
          '@media (prefers-reduced-motion: reduce) { .spin { animation: none; } }',
        ].join('\n');

        function svgNode(name, attributes) {
          var node = document.createElementNS(SVG, name);
          for (var key in attributes) node.setAttribute(key, attributes[key]);
          return node;
        }

        // The icons of design/Confirmation.dc.html. Meaning never rests on colour:
        // each outcome has its own shape and its own words.
        function icon(tone) {
          var svg = svgNode('svg', { viewBox: '0 0 18 18', fill: 'none', 'aria-hidden': 'true' });
          var line = { 'stroke-width': '1.8', 'stroke-linecap': 'round', 'stroke-linejoin': 'round' };
          var add = function (name, attributes, style) {
            var node = svgNode(name, Object.assign({}, attributes));
            if (style) node.setAttribute('style', style);
            svg.appendChild(node);
            return node;
          };
          if (tone === 'progress') {
            add('circle', Object.assign({ cx: 9, cy: 9, r: 7 }, line), 'stroke: var(--border)');
            add('path', Object.assign({ d: 'M9 2a7 7 0 0 1 7 7', class: 'spin' }, line), 'stroke: var(--accent)');
          } else if (tone === 'saved') {
            add('circle', Object.assign({ cx: 9, cy: 9, r: 7 }, line), 'stroke: var(--accent)');
            add('path', Object.assign({ d: 'M5.8 9.3l2.2 2.2 4.3-4.8' }, line), 'stroke: var(--accent)');
          } else if (tone === 'missing') {
            add('circle', { cx: 9, cy: 9, r: 7, 'stroke-width': '1.8' }, 'stroke: var(--notice)');
            add('path', { d: 'M9 2a7 7 0 0 0 0 14z' }, 'fill: var(--notice)');
          } else if (tone === 'link') {
            add('path', Object.assign({ d: 'M7.6 10.4a3 3 0 0 0 4.2 0l2.4-2.4a3 3 0 0 0-4.2-4.2l-.9.9' }, line), 'stroke: var(--text)');
            add('path', Object.assign({ d: 'M10.4 7.6a3 3 0 0 0-4.2 0L3.8 10a3 3 0 0 0 4.2 4.2l.9-.9' }, line), 'stroke: var(--text)');
          } else if (tone === 'info') {
            // Deleted in Koru since (design/Panel.dc.html): a plain "i".
            add('circle', Object.assign({ cx: 9, cy: 9, r: 7 }, line), 'stroke: var(--text)');
            add('path', Object.assign({ d: 'M9 8.2v4.4' }, line), 'stroke: var(--text)');
            add('circle', { cx: 9, cy: 5.6, r: 0.6 }, 'fill: var(--text)');
          } else if (tone === 'not_saved') {
            add('circle', Object.assign({ cx: 9, cy: 9, r: 7 }, line), 'stroke: var(--error)');
            add('path', Object.assign({ d: 'M6.5 6.5l5 5M11.5 6.5l-5 5' }, line), 'stroke: var(--error)');
          } else {
            // needs_you: the filled square of the needs-you mark.
            add('rect', { x: 2, y: 2, width: 14, height: 14, rx: 3.5 }, 'fill: var(--notice)');
            add('path', { d: 'M9 5.2v4.6', 'stroke-width': '1.9', 'stroke-linecap': 'round' }, 'stroke: var(--on-notice)');
            add('circle', { cx: 9, cy: 12.6, r: 1.1 }, 'fill: var(--on-notice)');
          }
          return svg;
        }

        function textNode(className, text) {
          var node = document.createElement('div');
          node.className = className;
          node.textContent = text;
          return node;
        }

        var host = null;
        var card = null;
        var head = null;
        var actions = null;
        var timer = null;
        var pending = null;
        var hovered = false;
        var focused = false;
        var settled = false;
        var busy = false;
        var port = null;

        // The port held while the view says Saving… (above).
        function hold() {
          if (port) return;
          var mine;
          try {
            mine = chrome.runtime.connect({ name: 'koru-confirmation' });
          } catch (e) {
            return; // The extension was updated or removed since this page was shown.
          }
          port = mine;
          mine.onDisconnect.addListener(function () {
            if (port !== mine) return;
            port = null;
            if (settled || !host || !host.isConnected) return;
            hide();
            try {
              var sent = chrome.runtime.sendMessage({ type: 'koru-clip-stopped' });
              if (sent && typeof sent.catch === 'function') sent.catch(function () {});
            } catch (e) {
              // No extension to start: nothing more to do.
            }
          });
        }

        function release() {
          var mine = port;
          port = null;
          if (!mine) return;
          try {
            mine.disconnect();
          } catch (e) {
            // Already gone.
          }
        }

        // Ask the background to act on the clip. Only the person's own press:
        // a page's script cannot make one the browser marks as trusted.
        function press(event, clipId, action) {
          if (!event.isTrusted || busy) return;
          busy = true;
          var buttons = actions.querySelectorAll('button');
          for (var i = 0; i < buttons.length; i++) buttons[i].setAttribute('aria-disabled', 'true');
          try {
            chrome.runtime.sendMessage({ type: 'koru-clip-action', action: action, clip_id: clipId });
          } catch (e) {
            // The extension was updated or removed since this page was shown.
          }
        }

        function build() {
          host = document.createElement('koru-confirmation');
          var shadow = host.attachShadow({ mode: 'closed' });
          var sheet = new CSSStyleSheet();
          sheet.replaceSync(CSS);
          shadow.adoptedStyleSheets = [sheet];
          card = document.createElement('div');
          card.className = 'card';
          head = document.createElement('div');
          head.className = 'head';
          head.setAttribute('role', 'status');
          head.setAttribute('aria-live', 'polite');
          head.setAttribute('aria-atomic', 'true');
          actions = document.createElement('div');
          actions.className = 'actions';
          actions.hidden = true;
          card.appendChild(head);
          card.appendChild(actions);
          card.addEventListener('pointerenter', function () {
            hovered = true;
            clearTimeout(timer);
          });
          card.addEventListener('pointerleave', function () {
            hovered = false;
            if (settled && !focused) later();
          });
          card.addEventListener('focusin', function () {
            focused = true;
            clearTimeout(timer);
          });
          card.addEventListener('focusout', function () {
            focused = false;
            if (settled && !hovered) later();
          });
          shadow.appendChild(card);
        }

        function place(dir) {
          // Near the Koru button: the toolbar's end, which mirrors with the language.
          var side = dir === 'rtl' ? 'left' : 'right';
          host.setAttribute(
            'style',
            'all: initial !important; position: fixed !important; top: 16px !important; ' +
              side + ': 16px !important; z-index: 2147483647 !important; display: block !important;',
          );
          if (!host.isConnected) (document.documentElement || document).appendChild(host);
        }

        function hide() {
          clearTimeout(timer);
          release();
          if (host && host.isConnected) host.remove();
        }

        function later() {
          clearTimeout(timer);
          timer = setTimeout(function () {
            if (!hovered && !focused) hide();
          }, SETTLED_FOR_MS);
        }

        function fill(view) {
          head.replaceChildren();
          card.setAttribute('dir', view.dir === 'rtl' ? 'rtl' : 'ltr');
          if (view.lang) card.setAttribute('lang', view.lang);
          head.appendChild(icon(view.tone));
          var words = document.createElement('div');
          words.className = 'words';
          words.appendChild(textNode('title', view.title));
          (view.reasons || []).forEach(function (reason) {
            words.appendChild(textNode('reason', reason));
          });
          if (view.detail) words.appendChild(textNode('detail', view.detail));
          // An action that could not be done says so last, just above the
          // buttons that come back (act.mjs).
          if (view.notice) words.appendChild(textNode('reason', view.notice));
          head.appendChild(words);
          fillActions(view);
        }

        function fillActions(view) {
          busy = false;
          actions.replaceChildren();
          var list = view.clip_id ? view.actions || [] : [];
          list.forEach(function (item, index) {
            var button = document.createElement('button');
            button.type = 'button';
            button.className =
              index === 0 && (item.action === 'open' || item.action === 'retry') ? 'primary' : 'secondary';
            button.textContent = item.label;
            button.addEventListener('click', function (event) {
              press(event, view.clip_id, item.action);
            });
            actions.appendChild(button);
          });
          actions.hidden = list.length === 0;
        }

        function show(view) {
          if (!host) build();
          var fresh = !host.isConnected;
          place(view.dir);
          clearTimeout(timer);
          clearTimeout(pending);
          settled = view.settled === true;
          if (settled) release();
          else hold();
          if (fresh) {
            // A live region is announced when its content changes, so it goes
            // into the page empty and is filled a moment later.
            head.replaceChildren();
            actions.replaceChildren();
            actions.hidden = true;
            focused = false;
            pending = setTimeout(function () {
              fill(view);
            }, 50);
          } else {
            fill(view);
          }
          if (settled && !hovered && !focused) later();
        }

        return { show: show, hide: hide };
      })();
