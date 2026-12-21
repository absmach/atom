// The canvas's half in the app's page while it is developed: which element is
// under the pointer, where elements are, and changes tried on them. It speaks
// only to the page that framed it, with the token it was served with, and
// nothing it hears runs as code.
//
// Served by whoever frames the app (Proton's gateway, or Atomic's), as
// `<script type="module" src="…/page.js" data-token="…">`, before the app's
// own scripts. Its messages are in `protocol.ts`.

const me =
  document.currentScript ?? document.querySelector("script[data-atom-canvas]");
const token =
  me?.dataset.token ?? new URL(import.meta.url).searchParams.get("token");
const MARK = "data-at";
const VERSION = 1;

/** Each element written in JSX gets the file and place it was written at, as
 * React's development build is told them. */
globalThis.__atomCanvasMarks = (runtime) => {
  const root = me?.dataset.root ?? "";
  const mark = (make) =>
    function (type, props, key, isStatic, source, self) {
      if (
        typeof type === "string" &&
        source?.fileName &&
        props &&
        !(MARK in props)
      ) {
        const file = source.fileName.startsWith(root)
          ? source.fileName.slice(root.length)
          : source.fileName;
        props = {
          ...props,
          [MARK]: `${file}:${source.lineNumber}:${source.columnNumber - 1}`,
        };
      }
      return make.call(this, type, props, key, isStatic, source, self);
    };
  if (runtime?.jsxDEV && !runtime.jsxDEV.__atom) {
    runtime.jsxDEV = mark(runtime.jsxDEV);
    runtime.jsxDEV.__atom = true;
  }
  return runtime;
};

if (window.parent !== window && token) {
  let parent = null;
  let picking = false;
  let hovered = null;
  let pins = [];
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

  /** What a person would call the element: its mark, a selector that finds
   * it again without one, and what it shows. */
  const describe = (el) => {
    const r = el.getBoundingClientRect();
    return {
      at: el.closest(`[${MARK}]`)?.getAttribute(MARK) ?? null,
      exact: el.hasAttribute(MARK),
      selector: selector(el),
      tag: el.tagName.toLowerCase(),
      leaf: el.children.length === 0,
      text: (el.innerText ?? el.textContent ?? "").trim().slice(0, 200),
      classes: typeof el.className === "string" ? el.className : "",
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
  const find = (pin) =>
    (pin.at && document.querySelector(`[${MARK}="${CSS.escape(pin.at)}"]`)) ||
    (pin.selector && document.querySelector(pin.selector)) ||
    null;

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

  // Where each pinned element is now, at most once a frame.
  let queued = false;
  const place = () => {
    if (queued || !pins.length) return;
    queued = true;
    requestAnimationFrame(() => {
      queued = false;
      const rects = {};
      for (const pin of pins) {
        const r = find(pin)?.getBoundingClientRect();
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

  /** Changes shown before they are written: text and classes, by element. */
  const tried = new Map();
  const tryOn = (change) => {
    const el = find(change);
    if (!el) return false;
    if (!tried.has(el))
      tried.set(el, { text: el.textContent, classes: el.className });
    if (typeof change.text === "string") el.textContent = change.text;
    if (typeof change.classes === "string") el.className = change.classes;
    return true;
  };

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
          marks: !!document.querySelector(`[${MARK}]`),
          version: VERSION,
        });
        break;
      case "pick":
        picking = !!m.on;
        if (!box.isConnected) document.documentElement.append(box);
        document.documentElement.style.cursor = picking ? "crosshair" : "";
        if (!picking) show(null);
        break;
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
        for (const [el, was] of tried) {
          el.textContent = was.text;
          el.className = was.classes;
        }
        tried.clear();
        break;
    }
  });
}
