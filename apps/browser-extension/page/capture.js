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
//   Turndown sees it, so no original address, and no embedded data, is in the
//   Markdown the page gives. The address travels in the picture list instead
//   (D40); past the list's 200, the background writes an `http` or `https`
//   one as a link (contract §3).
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

  /** An attribute as Turndown writes it: runs of line breaks made one. */
  function cleanAttribute(value) {
    return value ? value.replace(/(\n+\s*)+/g, '\n') : '';
  }

  /** Whether Turndown writes `node` inside a link: an ancestor `a` with an `href`. */
  function insideLink(node) {
    for (var up = node.parentNode; up; up = up.parentNode) {
      if (up.nodeName === 'A' && up.getAttribute && up.getAttribute('href')) return true;
    }
    return false;
  }

  /**
   * Gives every picture in `container` the address `koru-clip:<index>`, in
   * document order, and returns the list `{ index, url, loaded, alt, title,
   * in_link }`. `url` is the copy the browser holds when the page shows that
   * picture, else the article's address for it; `loaded` is whether the
   * browser had loaded it. `alt` is its alternative text; `title` its title as
   * Turndown writes it; `in_link` whether it sits inside a link. The
   * background needs those three to write a picture past the list's 200 as a
   * link (contract §3).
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
        alt: img.getAttribute('alt') || '',
        title: cleanAttribute(img.getAttribute('title')),
        in_link: insideLink(img),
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
