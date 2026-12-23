// Drafts shown over a page whose source stays as it is: a finished build, for
// a host that writes them all at once, later. The host sends the whole list
// each time, so a page that is loaded again, a change that is undone and one
// that someone else made are the same thing here.
//
// They lie on each other in their order. What a list has in common with the
// one before stays; the rest is taken off from the top, and the new put on.
// When the app draws something anew, all of it is taken off and put on again.
//
// For pages that `start` in `core.js` is given it for, as `drafts`.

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

export function drafts({ all, marksOf, mark, wordsOf, busy, say, changed }) {
  /** What lies on the page, from the first: each draft, the elements it was
   * for, and what was done, as `now` tells it and `back` undoes it. */
  const stack = [];
  /** Whether the host sent any list: without one, its source is written. */
  let on = false;

  const text = (node, to) => {
    const was = node.data;
    node.data = to;
    return {
      now: () => node.isConnected && node.data,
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
      now: () => el.isConnected && read().join(";"),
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
      now: () => el.isConnected && el.getAttribute(name),
      back: () => {
        if (el.getAttribute(name) !== put) return;
        if (was === null) el.removeAttribute(name);
        else el.setAttribute(name, was);
      },
    };
  };
  /** Something new, that no source has: its place is the draft's. */
  const added = (el) => ({
    now: () => el.isConnected,
    back: () => el.remove(),
  });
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
      now: () => home.isConnected && el.parentNode === parent,
      back: () => {
        if (first) homes.delete(el);
        // One that the app took out stays out.
        if (home.isConnected && el.parentNode === parent) home.replaceWith(el);
        else {
          home.remove();
          el.remove();
        }
      },
    };
  };

  /** The one written at `to` that is nearest to `el` in the page. */
  const near = (el, to, last) => {
    const there = all(to).filter((e) => !el.contains(e));
    // One of a list beside another: that is not written anywhere.
    if (all(to).includes(el)) return null;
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
    duplicate: (el, _, id) => {
      const copy = el.cloneNode(true);
      for (const e of copy.querySelectorAll("*")) {
        const at = marksOf(e)[0]?.at;
        mark(e, at ? `${id}/${at}` : null);
        e.removeAttribute("id");
      }
      copy.removeAttribute("id");
      mark(copy, id);
      el.after(copy);
      return added(copy);
    },
    group: (el, _, id) => {
      const box = document.createElement("div");
      mark(box, id);
      return taken(el, box, () => box.append(el));
    },
    insert: (el, { where, tag, classes, text }, id) => {
      if (!TAGS.test(tag)) return null;
      const made = document.createElement(tag);
      if (classes) made.className = classes;
      made.textContent = text;
      mark(made, id);
      if (where === "inside") el.append(made);
      else el.after(made);
      return added(made);
    },
    move: (el, { to, where }) => {
      const next = near(el, to, where === "after");
      if (!next) return null;
      return taken(el, document.createComment(""), () => {
        if (where === "inside") next.append(el);
        else next[where](el);
      });
    },
  };

  const put = ({ id, at, change }) => {
    const seen = all(at);
    // Several go after one in the order they had.
    const order =
      change.kind === "move" && change.where === "after"
        ? [...seen].reverse()
        : seen;
    const done = order
      .map((el) => make[change.kind]?.(el, change, `#${id}`))
      .filter(Boolean);
    return { draft: { id, at, change }, seen, done };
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
        all(draft.at).every((el) => seen.includes(el)),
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

  return {
    on: () => on,
    show(list) {
      if (!on)
        app.observe(document.body, {
          subtree: true,
          childList: true,
          characterData: true,
        });
      on = true;
      const same = list.findIndex(
        (d, i) => JSON.stringify(d) !== JSON.stringify(stack[i]?.draft),
      );
      const common = same < 0 ? list.length : same;
      lay(list, stands() ? common : 0);
    },
  };
}
