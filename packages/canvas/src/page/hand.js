// What a hand does to the app's page on the canvas: pick an element, size it,
// drag it to another place, type over its words. The page shows it at once;
// the board is told what was done when the hand lets go, and has it written
// in the source. The pointer's place comes from the board, which keeps the
// pointer itself: the app never hears of it.

/** How near a line a resized edge jumps to it, in screen pixels. */
const SNAP = 5;
const HANDLE = 9;
const COLOUR = "#6d5dfc";
const STYLE = `
:host { all: initial; }
div { position: fixed; box-sizing: border-box; pointer-events: none; display: none; }
.over { border: calc(1px * var(--k)) solid ${COLOUR}; }
.same { border: calc(1px * var(--k)) dashed ${COLOUR}99; }
.on { border: calc(2px * var(--k)) solid ${COLOUR}; }
.ghost { background: ${COLOUR}22; border: calc(1px * var(--k)) solid ${COLOUR}; }
.grid { inset: 0; }
.line { background: #ec4899; }
.into { border: calc(2px * var(--k)) solid #ec4899; background: #ec489914; }
.grip { width: calc(${HANDLE}px * var(--k)); height: calc(${HANDLE}px * var(--k)); background: #fff; border: calc(1.5px * var(--k)) solid ${COLOUR}; border-radius: calc(2px * var(--k)); transform: translate(-50%, -50%); }
`;
const GRIPS = ["nw", "n", "ne", "e", "se", "s", "sw", "w"];

/** How many can be picked at a time. */
const MANY = 30;

/** What is about an element at its place. */
const PICKS = new Set(["point", "goto", "find", "type"]);

export function hands(page) {
  const { say, closest, marksOf, describe, nameOf, textOf, wordsOf } = page;
  const { together } = page;
  let on = false;
  /** The board's zoom: what is one pixel there is `1 / zoom` here. */
  let zoom = 1;
  /** How far apart the lines are that moves and sizes keep to; 0 for none. */
  let grid = 0;
  /** Whether a drag without Alt moves to anywhere. */
  let free = false;
  let selected = null;
  /** Others picked with it, that what is done to it is done to. */
  let also = [];
  const picked = () => (selected ? [selected, ...also] : []);
  /** Which picking it is: told again after a change, it is the same one. */
  let ref = 0;
  let hovered = null;
  let gesture = null;
  let typing = null;
  /** The elements of the layers last told. */
  let layers = [];

  // ---- What is drawn over the page, out of reach of its styles ----

  const host = document.createElement("atom-canvas-hand");
  host.setAttribute("aria-hidden", "true");
  host.style.cssText =
    "position:fixed;inset:0;pointer-events:none;z-index:2147483647";
  const root = host.attachShadow({ mode: "closed" });
  const make = (name) => {
    const d = document.createElement("div");
    d.className = name;
    root.append(d);
    return d;
  };
  root.append(
    Object.assign(document.createElement("style"), { textContent: STYLE }),
  );
  const sames = make("");
  const rest = make("");
  sames.style.display = rest.style.display = "contents";
  const net = make("grid");
  const over = make("over");
  const box = make("on");
  const ghost = make("ghost");
  const into = make("into");
  const lines = [make("line"), make("line")];
  /** Those of what a moved element is in line with, across and down. */
  const guides = [0, 1].map(() => [0, 1, 2].map(() => make("guide")));
  const grips = GRIPS.map(() => make("grip"));

  /** What was drawn around, and where that was. */
  let seen = [];
  /** Draw it again for as long as it moves. */
  const follow = () => {
    if (!on || !selected || !page.moved(seen)) return;
    draw();
    requestAnimationFrame(follow);
  };
  setInterval(follow, 200);

  const put = (d, r) => {
    if (!r) {
      d.style.display = "none";
      return;
    }
    Object.assign(d.style, {
      display: "block",
      left: `${r.x}px`,
      top: `${r.y}px`,
      width: `${r.width}px`,
      height: `${r.height}px`,
    });
  };
  const rectOf = (el) => {
    const { x, y, width, height } = el.getBoundingClientRect();
    return { x, y, width, height };
  };
  const seenAt = (el) => {
    const r = rectOf(el);
    seen.push([el, r]);
    return r;
  };
  /** Whether a width and a height mean anything to it. */
  const sizable = (el) =>
    el instanceof HTMLElement && getComputedStyle(el).display !== "inline";
  const gripAt = (r, g) => ({
    x: r.x + (g.includes("w") ? 0 : g.includes("e") ? r.width : r.width / 2),
    y: r.y + (g.includes("n") ? 0 : g.includes("s") ? r.height : r.height / 2),
  });

  let queued = false;
  /** Draw it all again, once a frame, and say where the picked one is. */
  const paint = () => {
    if (queued) return;
    queued = true;
    requestAnimationFrame(() => {
      queued = false;
      draw();
    });
  };
  let toldBox = "";
  let drawnAt = 0;
  /** Whether the app changed, and not only what is drawn over it. */
  const others = (records) =>
    records.some(
      (m) =>
        m.target !== host &&
        ![...m.addedNodes, ...m.removedNodes].includes(host),
    );
  const outline = (holder, els, name) =>
    holder.replaceChildren(
      ...els.map((e) => {
        const d = document.createElement("div");
        d.className = name;
        put(d, seenAt(e));
        return d;
      }),
    );
  const draw = () => {
    if (selected && !selected.isConnected) refind();
    // A modal dialog is above all else: what is drawn goes into it.
    const top = selected?.closest("dialog[open]") ?? document.documentElement;
    if (on && host.parentNode !== top) top.append(host);
    if (drawnAt !== zoom) {
      drawnAt = zoom;
      host.style.setProperty("--k", String(1 / zoom));
    }
    seen = [];
    const r = on && selected ? seenAt(selected) : null;
    put(
      over,
      on && hovered && hovered !== selected && !gesture?.moved
        ? seenAt(hovered)
        : null,
    );
    put(box, r);
    also = also.filter((e) => e.isConnected);
    outline(rest, r ? also : [], "on");
    const shown =
      r && !also.length && !typing && !gesture?.moved && sizable(selected);
    // Too small to hold them all: the corner alone.
    const small = r && Math.min(r.width, r.height) * zoom < HANDLE * 3;
    GRIPS.forEach((g, i) => {
      const d = grips[i];
      if (!shown || (small && g !== "se")) {
        d.style.display = "none";
        return;
      }
      const p = gripAt(r, g);
      Object.assign(d.style, {
        display: "block",
        left: `${p.x}px`,
        top: `${p.y}px`,
      });
    });
    const at = r && marksOf(selected)[0]?.at;
    const alike = at ? page.all(at).filter((e) => e !== selected) : [];
    outline(sames, alike.slice(0, 60), "same");
    const said = JSON.stringify(r);
    if (said !== toldBox) {
      toldBox = said;
      say("box", { rect: r });
    }
  };

  // ---- Which elements there are ----

  const parentOf = (el) => closest(el.parentElement);
  /** The elements to pick right under one, through those that are none. */
  const kidsOf = (el) =>
    [...el.children].flatMap((c) => {
      if (c === host) return [];
      if (closest(c) !== c) return c.closest("svg") ? [] : kidsOf(c);
      const r = c.getBoundingClientRect();
      return r.width && r.height ? [c] : [];
    });
  const layersOf = (el) => {
    const above = [];
    for (let p = parentOf(el); p; p = parentOf(p)) above.unshift(p);
    const out = above.slice(-12).map((e, depth) => ({ e, depth }));
    const parent = above.at(-1);
    const depth = out.length;
    for (const s of parent ? kidsOf(parent) : [el]) {
      if (out.length > 80) break;
      out.push({ e: s, depth });
      if (s === el)
        for (const e of kidsOf(el).slice(0, 40))
          out.push({ e, depth: depth + 1 });
    }
    return out;
  };

  /** Pick an element, or none, and tell of it. */
  const select = (el) => {
    if (typing && typing.el !== el) stopTyping(true);
    if (el !== selected) ref++;
    selected = el;
    also = [];
    tell();
  };
  /** Pick one more, or drop one of those picked. */
  const toggle = (el) => {
    if (!selected) return select(el);
    if (typing) stopTyping(true);
    if (el === selected) {
      const [next = null, ...left] = also;
      select(next);
      also = left;
    } else if (also.includes(el)) also = also.filter((e) => e !== el);
    // One within another goes where that goes.
    else if (
      also.length + 1 < MANY &&
      !picked().some((e) => e.contains(el) || el.contains(e))
    )
      also.push(el);
    tell();
  };
  const tell = () => {
    if (!selected) {
      layers = [];
      say("selected", { element: null });
      paint();
      return;
    }
    const found = layersOf(selected);
    layers = found.map((l) => l.e);
    where = { at: marksOf(selected)[0]?.at ?? null, rect: rectOf(selected) };
    also = also
      .filter((e) => e.isConnected)
      .sort((a, b) => (a.compareDocumentPosition(b) & 4 ? -1 : 1));
    wheres = also.map(rectOf);
    say("selected", {
      behind: behind(),
      also: also.map(describe),
      nth: also.filter((e) => selected.compareDocumentPosition(e) & 2).length,
      element: {
        ...describe(selected),
        ref,
        layers: found.map((l) => ({
          depth: l.depth,
          name: nameOf(l.e),
          text: textOf(l.e).slice(0, 40),
          current: l.e === selected,
        })),
      },
    });
    paint();
  };

  /** Where what is picked was, to find it when it was made anew. */
  let where = null;
  /** The same for the others. */
  let wheres = [];
  const nearest = (at, from = where?.rect) => {
    const far = (e) => {
      const r = rectOf(e);
      return from ? Math.hypot(r.x - from.x, r.y - from.y) : 0;
    };
    return page.all(at).sort((a, b) => far(a) - far(b))[0] ?? null;
  };
  const refind = () => {
    selected = where?.at ? nearest(where.at) : null;
    if (!settling) tell();
  };

  const under = (x, y) => closest(document.elementFromPoint(x, y));

  // ---- The pointer ----

  const point = ({ kind, x, y, alt, loose, add }) => {
    if (!on) return;
    switch (kind) {
      case "move":
        if (gesture) drag(x, y, alt, loose);
        else {
          hovered = under(x, y);
          say("cursor", { cursor: cursorAt(x, y) });
          paint();
        }
        break;
      case "down": {
        if (typing) stopTyping(true);
        const grip = gripUnder(x, y);
        const el = under(x, y);
        if (add) {
          if (el) toggle(el);
          break;
        }
        // Pressed inside what is picked, it is that which would be dragged; a
        // press that does not move picks what is under it.
        const within = el && picked().some((e) => e.contains(el));
        if (!grip && !within) select(el);
        if (!selected) break;
        gesture = {
          x,
          y,
          grip,
          el,
          moved: false,
          rect: rectOf(selected),
          size: getComputedStyle(selected),
          lines: grip ? linesFor(selected) : null,
          from: cornerOf(selected.parentElement ?? selected),
        };
        const { width, height, translate } = gesture.size;
        gesture.size = {
          width: parseFloat(width) || gesture.rect.width,
          height: parseFloat(height) || gesture.rect.height,
          translate: (translate === "none" ? "" : (translate ?? ""))
            .split(" ")
            .map((n) => parseFloat(n) || 0),
        };
        break;
      }
      case "up":
        drop();
        break;
      case "double": {
        const el = under(x, y);
        if (el && (el !== selected || also.length)) select(el);
        type();
        break;
      }
      case "leave":
        hovered = null;
        paint();
        break;
      case "cancel":
        cancel();
        break;
    }
  };

  const gripUnder = (x, y) => {
    if (!selected || also.length || !sizable(selected)) return null;
    const r = rectOf(selected);
    const near = (HANDLE / 2 + 2) / zoom;
    const small = Math.min(r.width, r.height) * zoom < HANDLE * 3;
    return (
      (small ? ["se"] : GRIPS).find((g) => {
        const p = gripAt(r, g);
        return Math.abs(p.x - x) <= near && Math.abs(p.y - y) <= near;
      }) ?? null
    );
  };
  const cursorAt = (x, y) => {
    const grip = gripUnder(x, y);
    return grip ? `${grip}-resize` : "default";
  };

  const drag = (x, y, alt, loose) => {
    const g = gesture;
    const dx = x - g.x;
    const dy = y - g.y;
    if (!g.moved && Math.hypot(dx, dy) * zoom < 4) return;
    g.moved = true;
    if (g.grip) size(g, dx, dy, alt || loose);
    else if (!!alt !== free && !also.length) nudge(g, dx, dy, loose);
    else carry(g, x, y, dx, dy);
    paint();
  };

  const tryStyle = (style) => {
    gesture.style = style;
    page.tryStyle(selected, style);
  };

  /** Lines a resized edge jumps to: the insides of what holds the element,
   * and its neighbours' edges. */
  const linesFor = (el) => {
    const out = { x: [], y: [] };
    const parent = el.parentElement;
    if (!parent) return out;
    const p = parent.getBoundingClientRect();
    const s = getComputedStyle(parent);
    const pad = (side) =>
      (parseFloat(s[`padding${side}`]) || 0) +
      (parseFloat(s[`border${side}Width`]) || 0);
    out.x.push(p.left + pad("Left"), p.right - pad("Right"));
    out.y.push(p.top + pad("Top"), p.bottom - pad("Bottom"));
    for (const e of [...parent.children].slice(0, 80)) {
      if (e === el || e === host) continue;
      const r = e.getBoundingClientRect();
      if (!r.width || !r.height) continue;
      out.x.push(r.left, r.right);
      out.y.push(r.top, r.bottom);
    }
    return out;
  };
  /** Where the grid begins: inside what holds the element, so that it comes to
   * whole steps from its edges, wherever the page is scrolled to. */
  const cornerOf = (el) => {
    const r = el.getBoundingClientRect();
    const s = getComputedStyle(el);
    const at = (side) =>
      (parseFloat(s[`padding${side}`]) || 0) +
      (parseFloat(s[`border${side}Width`]) || 0);
    return { x: r.left + at("Left"), y: r.top + at("Top") };
  };
  const toGrid = (edge, from) =>
    grid ? from + Math.round((edge - from) / grid) * grid : edge;
  /** Show it, with fewer of its lines where they would be too close to see. */
  const showGrid = (from) => {
    let step = grid;
    while (step && step * zoom < 8) step *= 2;
    const line = `${COLOUR}40 ${1 / zoom}px, transparent ${1 / zoom}px`;
    Object.assign(net.style, {
      display: step ? "block" : "none",
      backgroundImage: `linear-gradient(90deg, ${line}), linear-gradient(${line})`,
      backgroundSize: `${step}px ${step}px`,
      backgroundPosition: `${from.x}px ${from.y}px`,
    });
  };
  const snap = (edge, to) => {
    const near = to.filter((l) => Math.abs(l - edge) <= SNAP / zoom);
    return near.sort((a, b) => Math.abs(a - edge) - Math.abs(b - edge))[0];
  };

  const size = (g, dx, dy, free) => {
    const style = {};
    const r = g.rect;
    put(lines[0], null);
    put(lines[1], null);
    const thin = 1 / zoom;
    if (!free) showGrid(g.from);
    else put(net, null);
    if (/[ew]/.test(g.grip)) {
      const west = g.grip.includes("w");
      const edge = (west ? r.x : r.x + r.width) + dx;
      const line = free ? undefined : snap(edge, g.lines.x);
      const to = line ?? (free ? edge : toGrid(edge, g.from.x));
      const by = to - (west ? r.x : r.x + r.width);
      style.width = `${Math.max(1, Math.round(g.size.width + (west ? -by : by)))}px`;
      if (line !== undefined)
        put(lines[0], { x: line, y: 0, width: thin, height: innerHeight });
    }
    if (/[ns]/.test(g.grip)) {
      const north = g.grip.includes("n");
      const edge = (north ? r.y : r.y + r.height) + dy;
      const line = free ? undefined : snap(edge, g.lines.y);
      const to = line ?? (free ? edge : toGrid(edge, g.from.y));
      const by = to - (north ? r.y : r.y + r.height);
      style.height = `${Math.max(1, Math.round(g.size.height + (north ? -by : by)))}px`;
      if (line !== undefined)
        put(lines[1], { x: 0, y: line, width: innerWidth, height: thin });
    }
    tryStyle(style);
  };

  /** The edges and middles of all else that shows on the screen: what one that
   * is moved comes in line with. */
  const around = (el) => {
    const out = { x: [], y: [] };
    const add = (r) => {
      out.x.push(r.left, r.left + r.width / 2, r.right);
      out.y.push(r.top, r.top + r.height / 2, r.bottom);
    };
    add(new DOMRect(0, 0, innerWidth, innerHeight));
    let left = 400;
    for (const e of document.body.querySelectorAll("*")) {
      if (e === host || el.contains(e) || closest(e) !== e) continue;
      const r = e.getBoundingClientRect();
      if (r.width < 4 || r.height < 4 || r.bottom < 0 || r.top > innerHeight)
        continue;
      add(r);
      if (!--left) break;
    }
    return out;
  };
  /** Where something that is `long` comes to from `at`: in line with another,
   * by its edges or its middle, or else to the grid. */
  const lineUp = (at, long, to, from) => {
    const own = [0, long / 2, long];
    const [best] = own
      .map((o) => (snap(at + o, to) ?? Number.NaN) - at - o)
      .filter((by) => !Number.isNaN(by))
      .sort((a, b) => Math.abs(a) - Math.abs(b));
    if (best === undefined) return { at: toGrid(at, from), on: [] };
    const there = at + best;
    const on = own.filter((o) => to.some((l) => Math.abs(l - there - o) < 0.5));
    return { at: there, on: on.map((o) => there + o) };
  };
  const showGuides = (across, down) => {
    const thin = 1 / zoom;
    const dots = (way) =>
      `repeating-linear-gradient(${way}, #f59e0b 0 ${2 * thin}px, transparent 0 ${5 * thin}px)`;
    guides[0].forEach((d, i) => {
      const x = across[i];
      d.style.backgroundImage = dots("180deg");
      put(
        d,
        x === undefined ? null : { x, y: 0, width: thin, height: innerHeight },
      );
    });
    guides[1].forEach((d, i) => {
      const y = down[i];
      d.style.backgroundImage = dots("90deg");
      put(
        d,
        y === undefined ? null : { x: 0, y, width: innerWidth, height: thin },
      );
    });
  };

  const nudge = (g, dx, dy, loose) => {
    const [x = 0, y = 0] = g.size.translate;
    g.drop = null;
    put(ghost, null);
    put(into, null);
    put(lines[0], null);
    if (loose) put(net, null);
    else showGrid(g.from);
    g.around ??= around(selected);
    const r = g.rect;
    const to = (at, long, way) =>
      loose ? { at, on: [] } : lineUp(at, long, g.around[way], g.from[way]);
    const across = to(r.x + dx, r.width, "x");
    const down = to(r.y + dy, r.height, "y");
    showGuides(across.on, down.on);
    const right = Math.round(x + across.at - r.x);
    tryStyle({ translate: `${right}px ${Math.round(y + down.at - r.y)}px` });
  };

  /** Drag it over the page: a line says where it would go. */
  const carry = (g, x, y, dx, dy) => {
    if (g.style) {
      page.untry();
      g.style = null;
    }
    put(net, null);
    showGuides([], []);
    put(ghost, { ...g.rect, x: g.rect.x + dx, y: g.rect.y + dy });
    g.drop = placeAt(x, y);
    const d = g.drop;
    put(into, d?.where === "inside" ? rectOf(d.el) : null);
    put(lines[0], d && d.where !== "inside" ? d.line : null);
    say("cursor", { cursor: d ? "grabbing" : "not-allowed" });
  };

  /** What it would be put next to, or in, at a point. */
  const placeAt = (x, y) => {
    const carried = picked();
    const hit = document
      .elementsFromPoint(x, y)
      .find((e) => e !== host && !carried.some((c) => c.contains(e)));
    const fits = (e) => carried.every((c) => c !== e && together(c, e));
    for (let e = closest(hit); e; e = parentOf(e)) {
      if (carried.some((c) => e.contains(c)) || !leafy(e)) {
        const kids = kidsOf(e).filter(fits);
        if (kids.length) return beside(e, kids, x, y);
        if (!kidsOf(e).length && !textOf(e) && fits(e))
          return { el: e, where: "inside" };
      } else if (fits(e)) {
        const holder = parentOf(e);
        return beside(holder ?? e.parentElement, [e], x, y);
      }
    }
    return null;
  };
  /** One that has nothing in it to be put next to. */
  const leafy = (e) =>
    !kidsOf(e).length &&
    (!!textOf(e) ||
      e.matches("svg, img, input, select, textarea, video, canvas, iframe"));

  const beside = (holder, kids, x, y) => {
    const s = getComputedStyle(kids[0].parentElement ?? holder);
    const across = s.display.includes("flex")
      ? s.flexDirection.startsWith("row")
      : getComputedStyle(kids[0]).display.startsWith("inline") ||
        (s.display.includes("grid") &&
          s.gridTemplateColumns.split(" ").length > 1);
    const far = (r) =>
      Math.hypot(
        Math.max(r.left - x, 0, x - r.right),
        Math.max(r.top - y, 0, y - r.bottom),
      );
    const [el] = kids
      .map((e) => [e, far(e.getBoundingClientRect())])
      .sort((a, b) => a[1] - b[1])[0];
    const r = rectOf(el);
    const before = across ? x < r.x + r.width / 2 : y < r.y + r.height / 2;
    const thick = 3 / zoom;
    return {
      el,
      where: before ? "before" : "after",
      line: across
        ? {
            x: (before ? r.x : r.x + r.width) - thick / 2,
            y: r.y,
            width: thick,
            height: r.height,
          }
        : {
            x: r.x,
            y: (before ? r.y : r.y + r.height) - thick / 2,
            width: r.width,
            height: thick,
          },
    };
  };

  const clear = () => {
    for (const d of [net, ghost, into, ...lines, ...guides.flat()])
      put(d, null);
    paint();
  };
  /** Whether it would be put where it is: no change. */
  const stays = ({ el, where }) =>
    !also.length &&
    (where === "after"
      ? el.nextElementSibling === selected
      : where === "before" && el.previousElementSibling === selected);
  const drop = () => {
    const g = gesture;
    gesture = null;
    if (!g) return;
    clear();
    if (!g.moved) {
      // A click: on something inside what is picked, that.
      if (!g.grip && g.el && (g.el !== selected || also.length)) select(g.el);
      return;
    }
    if (g.style) say("resized", { style: g.style });
    else if (g.drop && !stays(g.drop))
      say("dropped", {
        marks: marksOf(g.drop.el),
        where: g.drop.where,
        behind: behind(),
      });
  };
  const cancel = () => {
    if (gesture?.style) page.untry();
    gesture = null;
    clear();
  };

  // ---- Typing over the words of an element ----

  const type = () => {
    const el = selected;
    const node = el && wordsOf(el);
    if (typing) return;
    if (!node || !(el instanceof HTMLElement)) {
      say("typing", { on: false });
      return;
    }
    typing = { el, node, was: node.data, kids: [...el.children] };
    el.contentEditable = "plaintext-only";
    // Only its own words: not what else is in it.
    for (const k of typing.kids) k.setAttribute("contenteditable", "false");
    window.focus();
    el.focus({ preventScroll: true });
    // One that cannot have the focus, as a disabled button, cannot be typed
    // in either.
    if (document.activeElement !== el) {
      stopTyping(false);
      return;
    }
    const range = document.createRange();
    range.selectNodeContents(node);
    const picked = getSelection();
    picked?.removeAllRanges();
    picked?.addRange(range);
    say("typing", { on: true });
    paint();
  };
  const stopTyping = (keep) => {
    const t = typing;
    if (!t) return;
    typing = null;
    t.el.removeAttribute("contenteditable");
    for (const k of t.kids) k.removeAttribute("contenteditable");
    const own = [...t.el.childNodes].filter((n) => n.nodeType === 3);
    const now = own
      .map((n) => n.data)
      .join("")
      .replace(/\s+/g, " ")
      .trim();
    // A framework keeps hold of the piece of text it made: that one stays.
    if (!t.node.isConnected) {
      if (own[0]) own[0].replaceWith(t.node);
      else t.el.append(t.node);
    }
    for (const n of own) if (n !== t.node && n.data.trim()) n.remove();
    for (const br of t.el.querySelectorAll(":scope > br"))
      if (!t.kids.includes(br)) br.remove();
    t.node.data = t.was;
    t.el.blur();
    say("typing", { on: false });
    const was = t.was.trim();
    if (keep && now && now !== was.replace(/\s+/g, " ")) {
      page.tryText(t.el, now);
      say("retyped", { text: now, was });
    }
    paint();
  };
  const key = (e) => {
    if (!typing) return;
    e.stopImmediatePropagation();
    if (e.type !== "keydown" || e.isComposing) return;
    if (e.key === "Enter" || e.key === "Escape") {
      e.preventDefault();
      stopTyping(e.key === "Enter");
    } else if (e.key === " " && typing.el.closest("button, summary")) {
      // A button takes a space for a press.
      e.preventDefault();
      document.execCommand("insertText", false, " ");
    }
  };
  for (const k of ["keydown", "keypress", "keyup"])
    addEventListener(k, key, true);
  addEventListener(
    "click",
    (e) => {
      if (!typing) return;
      e.preventDefault();
      e.stopImmediatePropagation();
    },
    true,
  );
  // Focus comes and goes as the board hands it over: gone for good, it is
  // done.
  addEventListener("blur", () =>
    setTimeout(() => typing && !document.hasFocus() && stopTyping(true), 100),
  );
  addEventListener(
    "input",
    (e) => {
      if (!typing) return;
      e.stopImmediatePropagation();
      paint();
    },
    true,
  );

  // ---- After the source changed ----

  /** When a change last came into the page, if anyone tells. */
  let updated = 0;
  let told = false;
  let wrote = 0;
  let writing = false;
  /** What is waited for: the change, to be picked at `at` when it shows. */
  let settling = null;
  let target = null;
  let listening = false;
  let other = 0;
  /** Whether the places told are those before what was just written. */
  const behind = () => writing && updated <= wrote;
  /** What was asked while the page drew: places are neither old nor new then. */
  const held = [];
  const between = () => settling && updated > wrote && !gesture && !typing;
  const listen = () => {
    if (listening) return;
    listening = true;
    // Where nobody tells, the page is watched instead.
    page
      .updates?.(() => {
        updated = performance.now();
        if (settling) return settling();
        // Someone else wrote it: what is picked may be elsewhere in it now.
        clearTimeout(other);
        other = setTimeout(() => {
          if (!selected || settling || writing || gesture || typing) return;
          if (!selected.isConnected) refind();
          tell();
        }, 100);
      })
      .then((can) => {
        told = can;
      });
  };
  const settled = () => {
    // The one that takes its place shows what was written.
    if (page.left()) return;
    settling = null;
    writing = false;
    const { at, also: others, keep } = target;
    if (keep) page.forget();
    else page.untry();
    const was = selected;
    if (at) selected = nearest(at) ?? selected;
    else if (at === null) selected = null;
    // Each by its place: a framework may use an element for another now.
    if (others)
      also = others.map((at, i) => nearest(at, wheres[i])).filter(Boolean);
    else if (selected !== was) also = [];
    if (selected && !selected.isConnected) refind();
    tell();
    say("settled");
    for (const m of held.splice(0)) hear(m);
  };
  const settle = (m) => {
    target = m;
    // Another element was picked meanwhile: that one, then.
    if (settling) return;
    if (m.drafted) return settled();
    let quiet = 0;
    const done = () => {
      clearTimeout(last);
      clearTimeout(quiet);
      changes.disconnect();
      settled();
    };
    // A framework draws a moment after it has the change: when it is quiet.
    const soon = () => {
      clearTimeout(quiet);
      quiet = setTimeout(done, 80);
    };
    // What the app itself changes before that is not it.
    const changes = new MutationObserver(
      (m) => others(m) && (!told || updated > wrote) && soon(),
    );
    changes.observe(document.body, {
      subtree: true,
      childList: true,
      attributes: true,
      characterData: true,
    });
    const last = setTimeout(done, 2000);
    settling = soon;
    if (updated > wrote) soon();
  };

  // ---- Moving about ----

  const goto = (to) => {
    if (to === "none") return select(null);
    if (typeof to === "number") return layers[to] && select(layers[to]);
    if (!selected) return;
    const parent = parentOf(selected);
    const kids = parent ? kidsOf(parent) : [];
    const i = kids.indexOf(selected);
    const next = {
      parent,
      child: kidsOf(selected)[0],
      next: kids[(i + 1) % kids.length],
      previous: kids[(i - 1 + kids.length) % kids.length],
    }[to];
    if (!next) return;
    select(next);
    next.scrollIntoView?.({ block: "nearest" });
  };

  /** Scroll what is under the pointer, or say there is nothing to. */
  const scroll = ({ x, y, dx, dy }) => {
    const can = (e, by, from, size, whole) =>
      by < 0 ? e[from] > 0 : by > 0 && e[from] + e[size] < e[whole] - 1;
    for (let e = document.elementFromPoint(x, y); e; e = e.parentElement) {
      const page = e === document.documentElement;
      const s = getComputedStyle(e);
      const flows = (o) => page || o === "auto" || o === "scroll";
      if (
        (flows(s.overflowY) &&
          can(e, dy, "scrollTop", "clientHeight", "scrollHeight")) ||
        (flows(s.overflowX) &&
          can(e, dx, "scrollLeft", "clientWidth", "scrollWidth"))
      ) {
        e.scrollBy({ left: dx, top: dy, behavior: "instant" });
        return;
      }
    }
    say("unused", { dx, dy });
  };

  addEventListener("scroll", () => on && paint(), true);
  addEventListener("resize", () => on && paint());
  new MutationObserver((m) => {
    if (on && selected && others(m)) paint();
  }).observe(document.documentElement, {
    subtree: true,
    childList: true,
    attributes: true,
    characterData: true,
  });

  /** What the board says of the hand. */
  const hear = (m) => {
    if (PICKS.has(m.type) && m.kind !== "move" && between()) {
      held.push(m);
      return;
    }
    switch (m.type) {
      case "edit":
        if (m.on) listen();
        else {
          stopTyping(true);
          cancel();
          hovered = null;
          host.remove();
        }
        on = !!m.on;
        zoom = m.zoom > 0 ? m.zoom : 1;
        grid = m.grid > 0 ? m.grid : 0;
        free = !!m.free;
        paint();
        break;
      case "point":
        point(m);
        break;
      case "scroll":
        scroll(m);
        break;
      case "goto":
        goto(m.to);
        break;
      case "find": {
        const el = page.find(m);
        if (el) select(el);
        else if (!selected) tell();
        break;
      }
      case "type":
        type();
        break;
      case "typed":
        stopTyping(true);
        break;
      case "writing":
        wrote = performance.now();
        writing = true;
        break;
      case "unwritten":
        writing = false;
        break;
      case "written":
        settle(m);
        break;
    }
  };

  return {
    /** The picked element, when the change is to what it is written as. */
    find: ({ at }) =>
      selected && (!at || marksOf(selected).some((m) => m.at === at))
        ? selected
        : null,
    hear,
    /** Whether something is being done to it right now. */
    busy: () => !!(gesture || typing),
    /** The page was changed under what is picked. */
    redrawn: () => {
      if (!on || !selected || writing || gesture || typing) return;
      if (selected.isConnected) tell();
      else refind();
    },
  };
}
