// Where elements come from in a page that React's development build draws:
// `src/page.tsx:12:4`, as its JSX runtime is told, and the components that drew
// each, as React keeps them. Whoever serves the page has the runtime
// (`react/jsx-dev-runtime`) handed to `__atomCanvasMarks`.

const MARK = "data-at";

/** Where each component is written, by the props of its element: the app's
 * own props stay as they are. `n` tells a newer one from an older. */
const written = new WeakMap();
let count = 0;
/** Which text of each file is on the page, for what React made anew. */
const versions = new Map();
const nameOf = (type) => {
  // What `memo` and `forwardRef` hold.
  const held = type.render ?? type.type;
  return type.displayName || type.name || (held ? nameOf(held) : "component");
};

const fileOf = (at) => at.replace(/:\d+:\d+$/, "");

/** Whether a component hands on what it does not know, a `style` among it, to
 * what it draws: `({ to, ...rest }) => <a {...rest}>`. Only the development
 * build is read so, where the code is as it was written. */
const passesOn = (type) => {
  const held = type?.render ?? type?.type;
  if (held) return passesOn(held);
  if (typeof type !== "function") return false;
  const code = Function.prototype.toString.call(type);
  const all =
    /^[^{(]*\(\s*\{[^)]*?\.\.\.\s*(\w+)\s*\}/.exec(code) ??
    /^(?:function\b[^(]*)?\(?\s*(\w+)\s*(?:[,)]|=>)/.exec(code);
  return (
    !!all &&
    new RegExp(`\\.\\.\\.\\s*${all[1]}\\b`).test(code.slice(all[0].length))
  );
};

/** Each element written in JSX gets the file and place it was written at, as
 * React's development build is told them. */
const marking = (root) => (runtime) => {
  const mark = (make) =>
    function (type, props, key, isStatic, source, self) {
      if (!source?.fileName || !props)
        return make.call(this, type, props, key, isStatic, source, self);
      // Whoever serves the page adds which text of the file it is.
      const [name, version] = source.fileName.split("?v=");
      const file = name.startsWith(root) ? name.slice(root.length) : name;
      if (version) versions.set(file, version);
      const at = `${file}:${source.lineNumber}:${source.columnNumber - 1}`;
      if (typeof type === "string" && !(MARK in props))
        props = { ...props, [MARK]: at };
      const made = make.call(this, type, props, key, isStatic, source, self);
      // A fragment or a context is no component: its type is a symbol, or an
      // object that has neither of these.
      const component =
        typeof type === "function" || (type && (type.render || type.type));
      if ((component || typeof type === "string") && made?.props)
        written.set(made.props, {
          at,
          version,
          name: component ? nameOf(type) : type,
          n: ++count,
        });
      return made;
    };
  if (runtime?.jsxDEV && !runtime.jsxDEV.__atom) {
    runtime.jsxDEV = mark(runtime.jsxDEV);
    runtime.jsxDEV.__atom = true;
  }
  return runtime;
};

/** `root` is the folder that places are told from. */
export function react({ root = "" } = {}) {
  globalThis.__atomCanvasMarks = marking(root);

  /** React's own record of the element, in its development build. */
  const fiberOf = (el) => {
    for (const k of Object.keys(el))
      if (k.startsWith("__reactFiber$")) return el[k];
    return null;
  };
  /** Of the two records React keeps, where the newer was written. */
  const placeOf = (f) => {
    const [a, b] = [f, f.alternate].map(
      (x) => x && (written.get(x.memoizedProps) ?? written.get(x.pendingProps)),
    );
    return a && b ? (a.n > b.n ? a : b) : (a ?? b);
  };
  /** The components the element is all there is of. */
  const wholeOf = (fiber) => {
    const whole = new Set();
    for (let f = fiber; f?.return; f = f.return) {
      const p = f.return;
      const only =
        !f.sibling &&
        [p.child, p.alternate?.child].some(
          (c) => c && (c === f || c === f.alternate),
        );
      // 5 is an element of the page, 3 the root, 4 a portal.
      if (!only || [3, 4, 5].includes(p.tag)) break;
      whole.add(p);
      if (p.alternate) whole.add(p.alternate);
    }
    return whole;
  };
  /** Where the element comes from: its own place, then the components that
   * drew it. */
  const marksOf = (el) => {
    const out = [];
    const at = el.getAttribute(MARK);
    const fiber = fiberOf(el);
    // Whose JSX it is written in.
    const by = (f) =>
      f?._debugOwner?.type ? { by: nameOf(f._debugOwner.type) } : {};
    const own = fiber && placeOf(fiber);
    if (at)
      out.push({
        at,
        // A copy of an element has props of its own.
        version: own?.at === at ? own.version : versions.get(fileOf(at)),
        name: el.tagName.toLowerCase(),
        whole: true,
        ...by(fiber),
      });
    if (!fiber) return out;
    const whole = wholeOf(fiber);
    for (let f = fiber._debugOwner; f && out.length < 12; f = f._debugOwner) {
      const place = placeOf(f);
      if (place)
        out.push({
          at: place.at,
          version: place.version,
          name: place.name,
          whole: whole.has(f),
          passes: passesOn(f.type),
          ...by(f),
        });
    }
    return out;
  };
  const own = (at) =>
    document.querySelectorAll(`[${MARK}="${CSS.escape(at)}"]`);
  return {
    marked: () => !!document.querySelector(`[${MARK}]`),
    marksOf,
    /** A component's by what it draws. */
    all: (at) => {
      const found = own(at);
      if (found.length) return [...found];
      return [...document.body.querySelectorAll("*")].filter((el) =>
        marksOf(el).some((m) => m.whole && m.at === at),
      );
    },
    /** In one file: every name there is known in both places. */
    together: (a, b) => {
      const files = new Set(
        marksOf(a)
          .filter((m) => m.whole)
          .map((m) => fileOf(m.at)),
      );
      return marksOf(b).some((m) => m.whole && files.has(fileOf(m.at)));
    },
  };
}
