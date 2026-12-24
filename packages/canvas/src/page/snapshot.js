// How an element looks, as data, for a page that is to show a copy of it and
// does not have it. A host keeps that between the two, so neither end trusts
// it: only elements and attributes that are named here are read, or built.
// None of them runs anything, and of what they load there are only pictures.

const DRAWN = "svg g path circle rect line polyline polygon ellipse".split(" ");
const KNOWN = new Set([
  ...DRAWN,
  ..."div span p h1 h2 h3 h4 h5 h6 strong em b i small br hr time".split(" "),
  ..."section article header footer nav main aside figure figcaption".split(
    " ",
  ),
  ..."a img button label form fieldset legend input textarea select".split(" "),
  ..."option ul ol li dl dt dd blockquote pre code".split(" "),
  ..."table thead tbody tfoot tr td th".split(" "),
]);
const PLAIN = new Set([
  ..."class role title alt type placeholder width height".split(" "),
  ..."viewBox fill stroke stroke-width stroke-linecap stroke-linejoin".split(
    " ",
  ),
  ..."d points cx cy r rx ry x y x1 y1 x2 y2".split(" "),
]);

/** Where a link or a picture goes: from the root of this site, or on another.
 * Null for what is no address, or one that would run. */
export const address = (said) => {
  if (!URL.canParse(said, document.baseURI)) return null;
  const to = new URL(said, document.baseURI);
  if (to.origin === location.origin) return to.pathname + to.search + to.hash;
  return /^https?:$/.test(to.protocol) ? to.href : null;
};

/** What an attribute may say, or null where it may not be there. */
const allowed = (name, said) => {
  if (name === "src" || name === "href") return address(said);
  if (name === "style")
    return /url\(|expression\(|javascript:/i.test(said) ? null : said;
  return PLAIN.has(name) || /^(aria|data)-[a-z-]+$/.test(name) ? said : null;
};

/** An element as data. `placeOf` says where one is written, if anywhere, and
 * `bare` takes what says so off a copy of it. */
export const read = (el, placeOf, bare) => {
  if (!KNOWN.has(el.localName)) return null;
  const alone = el.cloneNode(false);
  bare(alone);
  const attributes = {};
  for (const { name, value } of alone.attributes) {
    const said = allowed(name, value);
    if (said !== null) attributes[name] = said;
  }
  const children = [];
  for (const n of el.childNodes) {
    const child =
      n.nodeType === Node.TEXT_NODE
        ? n.data
        : n.nodeType === Node.ELEMENT_NODE && read(n, placeOf, bare);
    if (child) children.push(child);
  }
  const at = placeOf(el);
  return { tag: el.localName, attributes, children, ...(at ? { at } : {}) };
};

/** The element of such data; `placed` is told where each one is written. */
export const built = (data, placed) => {
  if (!data || !KNOWN.has(data.tag)) return null;
  const el = DRAWN.includes(data.tag)
    ? document.createElementNS("http://www.w3.org/2000/svg", data.tag)
    : document.createElement(data.tag);
  for (const [name, value] of Object.entries(data.attributes ?? {})) {
    const said = allowed(name, String(value));
    if (said !== null) el.setAttribute(name, said);
  }
  for (const child of data.children ?? []) {
    const n = typeof child === "string" ? child : built(child, placed);
    if (n) el.append(n);
  }
  if (data.at) placed(el, data.at);
  return el;
};
