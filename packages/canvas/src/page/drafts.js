// Drafts shown over a page whose source stays as it is: for a host that writes
// them all at once, later, or keeps them over a finished build. The host sends the whole list
// each time, so a page that is loaded again, a change that is undone and one
// that someone else made are the same thing here.
//
// They lie on each other in their order. What a list has in common with the
// one before stays; the rest is taken off from the top, and the new put on.
// When the app draws something anew, all of it is taken off and put on again.
//
// An element of another page is pasted from how it looked there, which the
// host sends along. That is held outside of this page, where the drafts for it
// and for what is in it lie on it too: the copy is of how it is by now.
//
// For pages that `start` in `core.js` is given it for, as `drafts`.

import { address, built, read } from "./snapshot.js";

/** What an `insert` may be: nothing that runs or loads anything. */
const TAGS = /^(p|h[1-6]|div|span|section|button)$/;
const plain = (s) => s.replace(/\s+/g, " ").trim();

/** What stands in the page where an element was, by the element. */
const homes = new WeakMap();
/** A framework takes an element out of where it put it, and puts others before
 * it there. One that a draft moved is not there: what stands for it is. */
let patched = false;
const patch = () => {
  if (patched) return;
  patched = true;
  const { removeChild, insertBefore } = Node.prototype;
  const away = (parent, el) => el && el.parentNode !== parent && homes.has(el);
  Node.prototype.removeChild = function (el) {
    if (!away(this, el)) return removeChild.call(this, el);
    el.remove();
    return el;
  };
  Node.prototype.insertBefore = function (el, next) {
    let to = next;
    while (away(this, to)) to = homes.get(to);
    // What stood for it is gone too: last, then.
    if (to !== next && to.parentNode !== this) to = null;
    return insertBefore.call(this, el, to);
  };
};

export function drafts(page) {
  const { wordsOf, pictureOf, busy, say, changed, redraws } = page;
  /** What is held for copies, by the place of each, and where all that is in
   * them is written: no page is asked, as it may know places by other names. */
  const held = document.createElement("div");
  const roots = new Map();
  const places = new WeakMap();
  const here = (el) => el.isConnected || held.contains(el);
  const marksOf = (el) =>
    places.has(el) ? [{ at: places.get(el) }] : page.marksOf(el);
  const all = (at) => [
    ...page.all(at),
    ...[...held.querySelectorAll("*")].filter((el) => places.get(el) === at),
  ];
  /** Give `el` a place, or none for null: it is to be where `by` is. */
  const mark = (el, at, by) => {
    if (!held.contains(by)) page.mark(el, at);
    else if (at !== null) places.set(el, at);
  };
  /** What lies on the page, from the first: each draft, the elements it was
   * for, and what was done, as `now` tells it and `back` undoes it. */
  const stack = [];
  /** Whether the host sent any list. */
  let on = false;
  /** Those that are off the page while the framework draws a change. */
  let waiting = null;

  const text = (node, to) => {
    const was = node.data;
    node.data = to;
    return {
      now: () => here(node) && node.data,
      // The app may have drawn it since: that is newer than what was here.
      back: () => {
        if (node.data === to) node.data = was;
      },
    };
  };
  const styled = (el, style) => {
    const names = Object.keys(style);
    const read = () => names.map((k) => el.style[k]);
    const was = read();
    for (const k of names) el.style[k] = style[k] ?? "";
    const put = read();
    return {
      now: () => here(el) && read().join(";"),
      back: () => {
        names.forEach((k, i) => {
          if (el.style[k] === put[i]) el.style[k] = was[i];
        });
        if (!el.getAttribute("style")) el.removeAttribute("style");
      },
    };
  };
  /** An attribute that was changed from `was`. */
  const attribute = (el, name, was) => {
    const put = el.getAttribute(name);
    return {
      now: () => here(el) && el.getAttribute(name),
      back: () => {
        if (el.getAttribute(name) !== put) return;
        if (was === null) el.removeAttribute(name);
        else el.setAttribute(name, was);
      },
    };
  };
  /** Something new, that no source has: its place is the draft's. */
  const added = (el) => ({
    now: () => here(el),
    back: () => el.remove(),
  });
  /** A copy of `el` after `next`, at `#id`, with its parts at `#id/`. */
  const copied = (el, next, id) => {
    const copy = el.cloneNode(true);
    const parts = copy.querySelectorAll("*");
    el.querySelectorAll("*").forEach((part, i) => {
      const at = marksOf(part)[0]?.at;
      mark(parts[i], at ? `${id}/${at}` : null, next);
      parts[i].removeAttribute("id");
    });
    copy.removeAttribute("id");
    mark(copy, id, next);
    next.after(copy);
    return added(copy);
  };
  /** `el` taken elsewhere by `to`, with `home` left where it was. */
  const taken = (el, home, to) => {
    patch();
    // Taken twice, the first is where the framework put it.
    const first = !homes.has(el);
    el.replaceWith(home);
    if (first) homes.set(el, home);
    to();
    const parent = el.parentNode;
    return {
      now: () => here(home) && el.parentNode === parent,
      back: () => {
        if (first) homes.delete(el);
        // One that the app took out stays out.
        if (here(home) && el.parentNode === parent) home.replaceWith(el);
        else {
          home.remove();
          el.remove();
        }
      },
    };
  };

  /** Every element of a place, in that text of its file where one is told. */
  const written = (at, version) =>
    version === undefined
      ? all(at)
      : all(at).filter((el) =>
          marksOf(el).some((m) => m.at === at && m.version === version),
        );
  /** What a draft is for. A component may only be given its words: then it is
   * what has them, of all that it draws. */
  const meant = ({ at, version, change }) => {
    const found = written(at, version);
    // A component may draw all of the app's pictures at one place.
    if (change.kind === "picture" && change.label !== undefined)
      return found.filter((el) => pictureOf(el) === change.label);
    if (change.kind !== "words" || !version || found.some(wordsOf))
      return found;
    return [...document.body.querySelectorAll("*")].filter(
      (el) =>
        wordsOf(el) &&
        marksOf(el).some((m) => m.at === at && m.version === version),
    );
  };

  /** The one written at `to` that is nearest to `el` in the page. */
  const near = (el, { to, version, where }) => {
    const last = where === "after";
    const found = written(to, version);
    const there = found.filter((e) => !el.contains(e));
    // One of a list beside another: that is not written anywhere.
    if (found.includes(el)) return null;
    for (let p = el.parentElement; p && there.length; p = p.parentElement) {
      const inside = there.filter((e) => p.contains(e));
      if (inside.length) return inside.at(last ? -1 : 0);
    }
    return null;
  };

  const make = {
    words: (el, { text: to, was }) => {
      const node = wordsOf(el);
      const same = node && (was == null || plain(node.data) === plain(was));
      return same ? text(node, to) : null;
    },
    look: (el, { look }) => styled(el, look),
    classes: (el, { classes }) => {
      const was = el.getAttribute("class");
      el.setAttribute("class", classes);
      return attribute(el, "class", was);
    },
    // Not taken out: the framework still has it.
    remove: (el) => styled(el, { display: "none" }),
    duplicate: (el, _, id) => copied(el, el, id),
    paste: (el, { of }, id) => {
      const from = all(of)[0];
      return from ? copied(from, el, id) : null;
    },
    picture: (el, { src }) => {
      const to = address(src);
      if (to === null) return null;
      if (el.localName !== "img") {
        // Over what stands for one, which the app goes on to draw.
        const img = document.createElement("img");
        img.alt = "";
        img.src = to;
        img.style.cssText =
          "position:absolute;inset:0;width:100%;height:100%;object-fit:cover;pointer-events:none";
        el.append(img);
        return added(img);
      }
      const srcset = el.getAttribute("srcset");
      const was = el.getAttribute("src");
      el.removeAttribute("srcset");
      el.setAttribute("src", to);
      const { now, back } = attribute(el, "src", was);
      return {
        now,
        back: () => {
          if (srcset !== null && el.getAttribute("src") === to)
            el.setAttribute("srcset", srcset);
          back();
        },
      };
    },
    group: (el, _, id) => {
      const box = document.createElement("div");
      mark(box, id, el);
      return taken(el, box, () => box.append(el));
    },
    insert: (el, { where, tag, classes, text }, id) => {
      if (!TAGS.test(tag)) return null;
      const made = document.createElement(tag);
      if (classes) made.className = classes;
      made.textContent = text;
      mark(made, id, el);
      if (where === "inside") el.append(made);
      else el.after(made);
      return added(made);
    },
    move: (el, change) => {
      const next = near(el, change);
      const { where } = change;
      if (!next) return null;
      return taken(el, document.createComment(""), () => {
        if (where === "inside") next.append(el);
        else next[where](el);
      });
    },
  };

  const put = (draft) => {
    const { id, change } = draft;
    const seen = meant(draft);
    // Several go after one in the order they had.
    const order =
      change.kind === "move" && change.where === "after"
        ? [...seen].reverse()
        : seen;
    const done = order
      .map((el) => make[change.kind]?.(el, change, `#${id}`))
      .filter(Boolean);
    return { draft, seen, done };
  };
  const off = (to) => {
    for (const layer of stack.splice(to).reverse())
      for (const d of layer.done.reverse()) d.back();
  };

  let told = "";
  /** Put `list` on, over what of it is there from `from`. */
  const lay = (list, from) => {
    off(from);
    for (const draft of list.slice(from)) stack.push(put(draft));
    // As all of it left them, and no draft alone.
    for (const layer of stack) layer.was = layer.done.map((d) => d.now());
    app.takeRecords();
    const missing = stack.filter((l) => !l.done.length).map((l) => l.draft.id);
    const now = JSON.stringify(missing);
    if (now !== told) say("drafted", { missing });
    told = now;
  };
  /** Whether the app has changed nothing of what lies on it. */
  const stands = () =>
    stack.every(
      ({ draft, seen, done, was }) =>
        done.every((d, i) => d.now() === was[i]) &&
        meant(draft).every((el) => seen.includes(el)),
    );

  let later = 0;
  const look = () => {
    if (!stack.length || stands()) return;
    clearTimeout(later);
    // Not under someone's hand.
    if (busy()) later = setTimeout(look, 100);
    else {
      lay(
        stack.map((l) => l.draft),
        0,
      );
      changed();
    }
  };
  const app = new MutationObserver(look);

  /** A framework finds the page as it left it, or it would change what is not
   * there. What lies on it is off until it has drawn, and nobody sees that:
   * the page is not painted in between. */
  const bare = () => {
    if (waiting || !stack.length) return;
    waiting = stack.map((l) => l.draft);
    off(0);
    requestAnimationFrame(() => {
      const list = waiting;
      waiting = null;
      lay(list, 0);
      changed();
    });
  };

  /** Have what `list` pastes from other pages, and no more. */
  const hold = (list) => {
    const wanted = new Map();
    for (const { change } of list)
      if (change.kind === "paste" && change.snapshot)
        wanted.set(change.root, change.snapshot);
    for (const [root, el] of roots)
      if (!wanted.has(root)) {
        el.remove();
        roots.delete(root);
      }
    for (const [root, data] of wanted) {
      const el = !roots.has(root) && built(data, (e, at) => places.set(e, at));
      if (!el) continue;
      held.append(el);
      roots.set(root, el);
    }
  };

  return {
    /** How the element at `at` looks without any draft, for a `paste` on
     * another page; null where there is none, or it cannot be copied. */
    snapshot(at) {
      const list = stack.map((l) => l.draft);
      off(0);
      try {
        const el = all(at)[0];
        const placeOf = (e) => marksOf(e)[0]?.at;
        return el ? read(el, placeOf, (e) => page.mark?.(e, null)) : null;
      } finally {
        if (!waiting) lay(list, 0);
      }
    },
    show(list) {
      if (!on) {
        app.observe(document.body, {
          subtree: true,
          childList: true,
          characterData: true,
        });
        redraws?.(bare);
      }
      on = true;
      hold(list);
      if (waiting) {
        waiting = list;
        return;
      }
      const same = list.findIndex(
        (d, i) => JSON.stringify(d) !== JSON.stringify(stack[i]?.draft),
      );
      const common = same < 0 ? list.length : same;
      lay(list, stands() ? common : 0);
    },
  };
}
