// SPDX-License-Identifier: MPL-2.0

// The page script: reads the page the person asked to save (TECHNICAL §9,
// "Finding the article"). A classic script, injected by the background with
// chrome.scripting.executeScript after lib/Readability.js, lib/turndown.js and
// lib/turndown-plugin-gfm.js, in the extension's isolated world. Its value is
// the reading, which the background turns into the capture (src/capture.mjs).
//
// - Readability's full reading on a copy of the document, always; its quick
//   isProbablyReaderable guess is never asked (R12 decides from the words).
// - Every picture of the article is written as `koru-clip:<index>` before
//   Turndown sees it, so no original address, and no embedded data, is ever in
//   the Markdown. The address travels in the picture list instead (D40).
// - The copy is never rendered, so reading it fetches nothing.
//
// Under Node (tests), the same file exports its functions instead of reading.

var koruClipPage = (function () {
  'use strict';

  /** The page's own pictures by address: the address the browser holds, and whether it loaded it. */
  function liveImages(doc) {
    var byAddress = new Map();
    var images = doc.images || [];
    for (var i = 0; i < images.length; i += 1) {
      var img = images[i];
      var entry = {
        url: img.currentSrc || img.src || '',
        loaded: Boolean(img.complete && img.naturalWidth > 0),
      };
      if (img.src) byAddress.set(img.src, entry);
      if (img.currentSrc) byAddress.set(img.currentSrc, entry);
    }
    return byAddress;
  }

  /**
   * Gives every picture in `container` the address `koru-clip:<index>`, in
   * document order, and returns the list `{ index, url, loaded }`. `url` is
   * the copy the browser holds when the page shows that picture, else the
   * article's address for it; `loaded` is whether the browser had loaded it.
   */
  function rewriteImages(container, live) {
    var found = [];
    var imgs = container.querySelectorAll('img');
    for (var index = 0; index < imgs.length; index += 1) {
      var img = imgs[index];
      var src = img.getAttribute('src') || '';
      var match = live.get(src);
      found.push({
        index: index,
        url: match ? match.url : src,
        loaded: match ? match.loaded : false,
      });
      img.setAttribute('src', 'koru-clip:' + index);
      img.removeAttribute('srcset');
    }
    return found;
  }

  function markdownOf(element) {
    /* global TurndownService, turndownPluginGfm */
    var service = new TurndownService({
      headingStyle: 'atx',
      hr: '---',
      bulletListMarker: '-',
      codeBlockStyle: 'fenced',
      fence: '```',
      emDelimiter: '_',
    });
    // Tables, strikethrough, task lists and highlighted code blocks.
    service.use(turndownPluginGfm.gfm);
    return service.turndown(element);
  }

  /** The reading of `doc`, as src/capture.mjs takes it. */
  function capture(doc) {
    var root = doc.documentElement;
    var reading = {
      url: doc.URL,
      title: doc.title || '',
      lang: (root && root.lang) || '',
      dir: (root && root.dir) || doc.dir || '',
      still_loading: doc.readyState !== 'complete',
      article: null,
    };
    var live = liveImages(doc);
    /* global Readability */
    var parsed = new Readability(doc.cloneNode(true), {
      // The article as an element of the copy, not as HTML to parse again.
      serializer: function (element) {
        return element;
      },
    }).parse();
    if (parsed && parsed.content) {
      var images = rewriteImages(parsed.content, live);
      reading.article = {
        title: parsed.title,
        site_name: parsed.siteName,
        author: parsed.byline,
        published: parsed.publishedTime,
        lang: parsed.lang,
        dir: parsed.dir,
        text: parsed.textContent || '',
        markdown: markdownOf(parsed.content),
        images: images,
      };
    }
    return reading;
  }

  return { liveImages: liveImages, rewriteImages: rewriteImages, capture: capture };
})();

// The script's value is what executeScript hands the background.
typeof module === 'object' && module && module.exports
  ? (module.exports = koruClipPage)
  : koruClipPage.capture(document);
