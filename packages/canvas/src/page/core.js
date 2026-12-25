// The canvas's half in the app's page while it is developed: which element is
// under the pointer, where elements are and come from, and changes tried on
// them. What a hand does to an element is in `hand.js`. It speaks only to the
// page that framed it, with the token it was served with, and nothing it hears
// runs as code. Its messages are in `../protocol.ts`.
//
// It knows no framework. What does is given to `start`:
//
//   origins  where elements come from (`attributes` here, or `react.js`)
//     marked()          whether the page says where its elements are written
//     marksOf(el)       the places of an element, its own first: `Mark[]`
//     all(at)           every element of a place
//     together(a, b)    whether one can be moved beside the other
//   updates  when a change of the source is in the page (`vite.js`)
//     (changed) => Promise<boolean>   calls `changed` each time; false when it
//                                     cannot tell, and the page is watched
//   reloads  when the page is about to load again (`vite.js`)
//     (asked) => void                 calls `asked`, and loads it once what
//                                     that returns is done
//   picture  takes a picture of the page (`picture.js`)
//     (still) => Promise<string>      a `data:` address, or null; stops once
//                                     `still()` says no
//   drafts   shows what no source says yet (`drafts.js`), for a host that keeps
//            drafts over a build. It needs `origins` to have `mark(el, at)`,
//            to give what a draft adds a place, or none for null
//   pictures  which elements are pictures, as a selector: `img`, and what of
//            the app's stands for one until there is any
//   redraws  when the framework is about to draw a change of the source
//     (asked) => void                 calls `asked` right before, each time:
//                                     drafts are off the page while it does
//
// A place is a string that only `origins` and who writes the source know the
// meaning of.

import { hands, scroller } from "./hand.js";

const VERSION = 8;

/** Places from an attribute that the server or the compiler gave each element:
 * all that a page needs of any framework. */
export const attributes = (name = "data-at") => ({
  marked: () => !!document.querySelector(`[${name}]`),
  marksOf: (el) => {
    const at = el.getAttribute(name);
    return at ? [{ at, name: el.tagName.toLowerCase(), whole: true }] : [];
  },
  all: (at) => [...document.querySelectorAll(`[${name}="${CSS.escape(at)}"]`)],
  /** Not two of a list, which are written once. */
  together: (a, b) => a.getAttribute(name) !== b.getAttribute(name),
  mark: (el, at) =>
    at === null ? el.removeAttribute(name) : el.setAttribute(name, at),
});

/** Answer the board that framed this page. `script` is the element it was
 * served by, with its `data-token`. */
export function start(
  script,
  {
    origins = attributes(),
    pictures = "img",
    updates,
    reloads,
    redraws,
    drafts,
    picture,
  } = {},
) {
  const token = script?.dataset.token;
  if (window.parent === window || !token) return;
  const { marked, marksOf, all, together } = origins;
  let parent = null;
  let picking = false;
  let hovered = null;
  let pins = [];
  /** The picture that is being taken. */
  let wanted = null;
  const box = document.createElement("div");
  box.setAttribute("aria-hidden", "true");
  box.style.cssText =
    "position:fixed;pointer-events:none;z-index:2147483647;border:2px solid #6d5dfc;background:#6d5dfc22;border-radius:3px;display:none;transition:all 60ms";

  const say = (type, more = {}) =>
    parent &&
    window.parent.postMessage(
      { atom: "canvas", v: VERSION, token, type, ...more },
      parent,
    );

  // A page that has to load again would be blank meanwhile. It stays as it is,
  // and the board puts a new one in its place once that is drawn.
  let left = false;
  reloads?.(() => {
    if (!parent) return undefined;
    left = true;
    say("stale", {
      path: location.pathname + location.search + location.hash,
      parts: document.body.getElementsByTagName("*").length,
      scroll: [scrollX, scrollY],
    });
    return new Promise(() => {});
  });

  /** Say when the page is drawn: quiet, and with about as much on it as the
   * one before; or quiet for longer, as it may well have less now. */
  const drawn = ({ parts = Number.POSITIVE_INFINITY, scroll = [0, 0] }) => {
    const began = performance.now();
    let last = began;
    const watch = new MutationObserver(() => {
      last = performance.now();
    });
    watch.observe(document.body, {
      subtree: true,
      childList: true,
      characterData: true,
    });
    const look = async () => {
      const now = performance.now();
      const has = document.body.getElementsByTagName("*").length;
      if (now - last < (has >= parts * 0.8 ? 100 : 400) && now - began < 4000)
        return setTimeout(look, 40);
      watch.disconnect();
      await document.fonts?.ready;
      if (scroll[0] || scroll[1]) scrollTo(scroll[0], scroll[1]);
      requestAnimationFrame(() => requestAnimationFrame(() => say("drawn")));
    };
    look();
  };

  /** The element a person means by `el`: the nearest that is written
   * somewhere, and a drawing as one. */
  const closest = (el) => {
    let e = el?.closest?.("svg")
      ? el.closest("svg")
      : el instanceof Element
        ? el
        : null;
    const inside = (x) =>
      x && x !== document.body && x !== document.documentElement;
    if (!marked()) return inside(e) ? e : null;
    while (inside(e) && !marksOf(e).some((m) => m.whole)) e = e.parentElement;
    return inside(e) ? e : null;
  };

  /** The one piece of text that is the element's own. */
  const wordsOf = (el) => {
    const own = [...el.childNodes].filter(
      (n) => n.nodeType === 3 && n.data.trim(),
    );
    return own.length === 1 ? own[0] : null;
  };
  /** What a picture is called; null for what is none. */
  const pictureOf = (el) =>
    el.matches(pictures)
      ? el.getAttribute("aria-label") || el.getAttribute("alt") || ""
      : null;
  const LOOK = [
    "display",
    "flexDirection",
    "backgroundColor",
    "color",
    "fontSize",
    "fontWeight",
    "fontStyle",
    "textAlign",
    "borderRadius",
    "padding",
    "margin",
    "gap",
    "width",
    "height",
    "translate",
  ];
  const textOf = (el) => (el.innerText ?? el.textContent ?? "").trim();
  const nameIn = (el, marks) =>
    marks.findLast((m) => m.whole)?.name ?? el.tagName.toLowerCase();

  /** What a person would call the element: its mark, a selector that finds
   * it again without one, and what it shows. */
  const describe = (el) => {
    const r = el.getBoundingClientRect();
    const marks = marksOf(el);
    const computed = getComputedStyle(el);
    return {
      ref: 0,
      at:
        marks.find((m) => m.whole)?.at ??
        (marked() && closest(el) && marksOf(closest(el))[0].at) ??
        null,
      exact: marks.some((m) => m.whole),
      marks,
      selector: selector(el),
      tag: el.tagName.toLowerCase(),
      name: nameIn(el, marks),
      text: textOf(el).slice(0, 200),
      words: wordsOf(el)?.data.trim() ?? null,
      picture: pictureOf(el),
      classes: typeof el.className === "string" ? el.className : "",
      look: Object.fromEntries(LOOK.map((k) => [k, computed[k] ?? ""])),
      same: marks[0] ? all(marks[0].at).length : 1,
      layers: [],
      screen: el.closest("[data-screen]")?.getAttribute("data-screen") ?? null,
      field: el.closest("[data-field]")?.getAttribute("data-field") ?? null,
      rect: { x: r.x, y: r.y, width: r.width, height: r.height },
    };
  };
  const selector = (el) => {
    const parts = [];
    for (
      let e = el;
      e && e !== document.body && parts.length < 6;
      e = e.parentElement
    ) {
      if (e.id) {
        parts.unshift(`#${CSS.escape(e.id)}`);
        break;
      }
      let part = e.tagName.toLowerCase();
      for (const a of [
        "data-field",
        "data-action",
        "data-screen",
        "data-part",
      ]) {
        if (e.hasAttribute(a))
          part += `[${a}="${CSS.escape(e.getAttribute(a))}"]`;
      }
      const same = [...(e.parentElement?.children ?? [])].filter(
        (s) => s.tagName === e.tagName,
      );
      if (same.length > 1) part += `:nth-of-type(${same.indexOf(e) + 1})`;
      parts.unshift(part);
    }
    return parts.join(" > ");
  };
  /** Many can be written at one place, as each use of a component is: the one
   * that the selector finds is meant, else one that shows. */
  const find = (pin) => {
    const one = pin.selector ? document.querySelector(pin.selector) : null;
    const written = pin.at ? all(pin.at) : [];
    if (!written.length || written.includes(one)) return one;
    return written.find((el) => el.getClientRects().length) ?? written[0];
  };

  /** The colours of the page's theme: its variables that are one. */
  const colours = () => {
    const names = new Set();
    const read = (rules) => {
      for (const r of rules) {
        if (/(^|,)\s*(:root|html|:host)\b/.test(r.selectorText ?? ""))
          for (const p of r.style) if (p.startsWith("--")) names.add(p);
        if (r.cssRules) read(r.cssRules);
      }
    };
    for (const sheet of document.styleSheets) {
      try {
        read(sheet.cssRules);
      } catch {
        // Another site's: it does not say.
      }
    }
    const now = getComputedStyle(document.documentElement);
    const out = {};
    for (const name of names) {
      const value = now.getPropertyValue(name).trim();
      if (Object.keys(out).length >= 40) break;
      if (value && globalThis.CSS?.supports?.("color", value))
        out[name] = value;
    }
    return out;
  };

  /** Every rule that gives the whole page its variables at all times: what
   * holds on small screens or in the dark only stays as it is. */
  const themes = () => {
    const out = [];
    const read = (rules) => {
      for (const r of rules) {
        const whole = (r.selectorText ?? "")
          .split(",")
          .some((s) => [":root", "html", ":host"].includes(s.trim()));
        if (whole) out.push(r.style);
        else if (r.constructor.name === "CSSLayerBlockRule") read(r.cssRules);
      }
    };
    for (const sheet of document.styleSheets) {
      try {
        if (!sheet.media.length) read(sheet.cssRules);
      } catch {
        // Another site's: it does not say.
      }
    }
    return out;
  };
  /** What rules said before other values were tried, by variable. */
  const themed = new Map();
  const tryTheme = (values) => {
    for (const [name, was] of themed)
      if (!(name in values)) {
        for (const [style, value] of was) style.setProperty(name, value);
        themed.delete(name);
      }
    for (const [name, value] of Object.entries(values)) {
      if (!name.startsWith("--")) continue;
      const was = themed.get(name) ?? new Map();
      themed.set(name, was);
      for (const style of themes()) {
        const now = style.getPropertyValue(name);
        if (!now) continue;
        if (!was.has(style)) was.set(style, now);
        style.setProperty(name, value);
      }
    }
  };

  const show = (el) => {
    if (!el) {
      box.style.display = "none";
      return;
    }
    const r = el.getBoundingClientRect();
    Object.assign(box.style, {
      display: "block",
      left: `${r.x}px`,
      top: `${r.y}px`,
      width: `${r.width}px`,
      height: `${r.height}px`,
    });
  };

  /** Whether any of these is not where it was: a theme that is tried, a font
   * or a picture that has loaded moves them, and no event tells of it. */
  const moved = (seen) =>
    seen.some(([el, was]) => {
      const r = el.getBoundingClientRect();
      return ["x", "y", "width", "height"].some((k) => r[k] !== was[k]);
    });

  // Where each pinned element is now, at most once a frame.
  let queued = false;
  let pinned = [];
  const place = () => {
    if (queued || !pins.length) return;
    queued = true;
    requestAnimationFrame(() => {
      queued = false;
      const rects = {};
      pinned = [];
      for (const pin of pins) {
        const el = find(pin);
        const r = el?.getClientRects().length && el.getBoundingClientRect();
        if (r) pinned.push([el, r]);
        rects[pin.key] = r
          ? { x: r.x, y: r.y, width: r.width, height: r.height }
          : null;
      }
      say("rects", { rects });
    });
  };

  const stop = (e) => {
    if (!picking) return;
    e.preventDefault();
    e.stopPropagation();
  };
  addEventListener(
    "pointermove",
    (e) => {
      if (!picking) return;
      hovered = e.target instanceof Element ? e.target : null;
      show(hovered);
    },
    true,
  );
  for (const kind of [
    "pointerdown",
    "mousedown",
    "pointerup",
    "mouseup",
    "submit",
  ])
    addEventListener(kind, stop, true);
  addEventListener(
    "click",
    (e) => {
      if (!picking || !(e.target instanceof Element)) return;
      stop(e);
      say("picked", { element: describe(e.target) });
    },
    true,
  );
  addEventListener("scroll", place, true);
  setInterval(() => moved(pinned) && place(), 250);
  // A turn of the wheel that nothing here scrolls by, or takes, is the board's:
  // more of the page may be out of its view.
  addEventListener(
    "wheel",
    (e) => {
      if (e.ctrlKey || e.metaKey || e.defaultPrevented) return;
      const k = e.deltaMode ? 30 : 1;
      const dx = (e.shiftKey ? e.deltaY : e.deltaX) * k;
      const dy = (e.shiftKey ? 0 : e.deltaY) * k;
      if (!scroller({ x: e.clientX, y: e.clientY, dx, dy }))
        say("unused", { dx, dy });
    },
    { passive: true },
  );
  // A pinch, or Ctrl and the wheel, zooms the board, not the page.
  addEventListener(
    "wheel",
    (e) => {
      if (!e.ctrlKey && !e.metaKey) return;
      e.preventDefault();
      say("wheel", {
        x: e.clientX,
        y: e.clientY,
        dy: e.deltaY,
        lines: e.deltaMode !== 0,
      });
    },
    { passive: false },
  );
  addEventListener("resize", place);
  new MutationObserver(place).observe(document.documentElement, {
    subtree: true,
    childList: true,
    attributes: true,
    characterData: true,
  });

  // An app that moves on its own says where it is.
  let path = location.pathname + location.search;
  setInterval(() => {
    const now = location.pathname + location.search;
    if (now !== path) {
      path = now;
      say("moved", { path });
    }
  }, 250);

  /** Changes shown before they are written: what each element was. */
  const tried = new Map();
  const remember = (el) => {
    if (!tried.has(el)) tried.set(el, { style: {} });
    return tried.get(el);
  };
  const tryStyle = (el, style) => {
    const was = remember(el);
    for (const [k, v] of Object.entries(style)) {
      if (!(k in was.style)) was.style[k] = el.style[k];
      el.style[k] = v ?? "";
    }
  };
  const tryText = (el, text) => {
    // Its own piece of text, which the framework may keep hold of.
    const node = wordsOf(el);
    if (!node && el.children.length) return false;
    const was = remember(el);
    was.text ??= [node, node ? node.data : el.textContent];
    if (node) node.data = text;
    else el.textContent = text;
    return true;
  };
  const tryOn = (change) => {
    const el = hand.find(change) ?? find(change);
    if (!el) return false;
    // What is written for one is written for all of its place.
    const mine = change.at ? all(change.at) : [];
    for (const e of mine.includes(el) ? mine : [el]) {
      if (typeof change.classes === "string") {
        remember(e).classes ??= e.className;
        e.className = change.classes;
      }
      if (change.style) tryStyle(e, change.style);
    }
    return typeof change.text !== "string" || tryText(el, change.text);
  };
  const untry = () => {
    for (const [el, was] of tried) {
      if (was.text) {
        const [node, text] = was.text;
        if (node) node.data = text;
        else el.textContent = text;
      }
      if (was.classes !== undefined) el.className = was.classes;
      Object.assign(el.style, was.style);
      if (!el.getAttribute("style")) el.removeAttribute("style");
    }
    tried.clear();
  };

  const hand = hands({
    say,
    closest,
    marksOf,
    describe,
    nameOf: (el) => nameIn(el, marksOf(el)),
    textOf,
    wordsOf,
    all,
    find,
    together,
    updates,
    tryStyle,
    tryText,
    untry,
    forget: () => tried.clear(),
    left: () => left,
    moved,
  });
  const over = drafts?.({
    all,
    marksOf,
    mark: origins.mark,
    wordsOf,
    pictureOf,
    redraws,
    say,
    busy: () => tried.size > 0 || hand.busy(),
    changed: () => hand.redrawn(),
  });

  addEventListener("message", (e) => {
    const m = e.data;
    if (e.source !== window.parent || m?.atom !== "canvas" || m.token !== token)
      return;
    // The first to know the token is the one to answer.
    parent ??= e.origin;
    if (e.origin !== parent) return;
    switch (m.type) {
      case "hello":
        say("ready", {
          path,
          marks: marked(),
          version: VERSION,
          colours: colours(),
        });
        if (m.behind) drawn(m.behind);
        break;
      case "pick":
        picking = !!m.on;
        if (!box.isConnected) document.documentElement.append(box);
        document.documentElement.style.cursor = picking ? "crosshair" : "";
        if (!picking) show(null);
        break;
      case "picture": {
        wanted = m.id;
        if (m.id === null) break;
        const still = () => wanted === m.id;
        Promise.resolve(picture?.(still) ?? null)
          .catch(() => null)
          .then((is) => still() && say("pictured", { id: m.id, picture: is }));
        break;
      }
      case "pins":
        pins = Array.isArray(m.pins) ? m.pins : [];
        place();
        break;
      case "show":
        show(find(m));
        break;
      case "try":
        say("tried", { key: m.key, ok: tryOn(m) });
        break;
      case "forget":
        tried.clear();
        break;
      case "untry":
        untry();
        break;
      case "drafts":
        // What was tried on it is among them now, or was refused.
        untry();
        over?.show(m.drafts ?? []);
        hand.redrawn();
        break;
      case "snapshot":
        say("snapshot", { id: m.id, snapshot: over?.snapshot(m.at) ?? null });
        hand.redrawn();
        break;
      case "theme":
        tryTheme(m.values ?? {});
        break;
      case "themed":
        for (const name of m.names ?? []) themed.delete(name);
        break;
      default:
        hand.hear(m);
    }
  });
}
