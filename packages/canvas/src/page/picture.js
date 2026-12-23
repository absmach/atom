// A small picture of the page as it is, which a board shows while the page is
// not there. The browser draws it: the page's elements and styles in an SVG,
// as an image, which loads nothing by itself. So fonts and images go along,
// and one that cannot be read is left out. What is typed in fields is too.

const WIDTH = 640;
/** Past this, drawing it would be felt by who works on the board. */
const MOST = 4000;
/** What was read for an earlier picture, by address. */
const known = new Map();

const data = (url) => {
  if (!known.has(url))
    known.set(
      url,
      fetch(url)
        .then((r) => (r.ok ? r.blob() : Promise.reject()))
        .then(
          (blob) =>
            new Promise((done, fail) => {
              const reader = new FileReader();
              reader.onload = () => done(reader.result);
              reader.onerror = fail;
              reader.readAsDataURL(blob);
            }),
        )
        .catch(() => null),
    );
  return known.get(url);
};

/** The rules of the page's stylesheets, with a sheet's own address for what
 * they load. */
const rules = () => {
  const out = [];
  const read = (sheet, base) => {
    let all = [];
    try {
      all = [...sheet.cssRules];
    } catch {
      // Another site's: nobody may read it.
    }
    for (const rule of all)
      if (rule.styleSheet) read(rule.styleSheet, rule.styleSheet.href ?? base);
      else out.push({ text: rule.cssText, font: rule.type === 5, base });
  };
  for (const sheet of [...document.styleSheets, ...document.adoptedStyleSheets])
    if (!sheet.disabled) read(sheet, sheet.href ?? document.baseURI);
  return out;
};

const URLS = /url\((["']?)(?!data:|#)([^"')]+)\1\)/g;

/** `text` with what it loads in it. */
const filled = async (text, base) => {
  const found = new Map();
  for (const [, , url] of text.matchAll(URLS))
    found.set(url, await data(new URL(url, base).href));
  return text.replace(URLS, (_, __, url) =>
    found.get(url) ? `url("${found.get(url)}")` : "none",
  );
};

/** The fonts in use: a sheet may have a file for every script there is. */
const used = () => {
  const plain = (name) => name.replace(/["']/g, "").toLowerCase();
  const loaded = [...document.fonts].filter((f) => f.status === "loaded");
  return ({ text }) =>
    loaded.some(
      (f) =>
        plain(text).includes(`font-family: ${plain(f.family)}`) &&
        (f.unicodeRange === "U+0-10FFFF" ||
          plain(text).includes(plain(f.unicodeRange))),
    );
};

const copy = async () => {
  const from = [...document.body.querySelectorAll("*")];
  if (from.length > MOST) return null;
  const body = document.body.cloneNode(true);
  const to = [...body.querySelectorAll("*")];
  const waits = from.map(async (el, i) => {
    const its = to[i];
    if (el.matches("script, noscript, iframe, object, embed, video, audio"))
      return its.remove();
    if (el.matches("input, textarea, select")) {
      for (const name of ["value", "checked"]) its.removeAttribute(name);
      if (el.matches("textarea")) its.textContent = "";
    }
    if (el.scrollTop || el.scrollLeft)
      for (const child of its.children)
        child.style.translate = `${-el.scrollLeft}px ${-el.scrollTop}px`;
    if (el.tagName === "IMG" || el.tagName === "CANVAS") {
      let src = null;
      try {
        src =
          el.tagName === "IMG"
            ? await data(el.currentSrc || el.src)
            : el.toDataURL();
      } catch {
        // Drawn from another site.
      }
      const img = document.createElement("img");
      for (const a of its.attributes)
        if (!/^(src|srcset|sizes|loading|on.*)$/i.test(a.name))
          img.setAttribute(a.name, a.value);
      const { width, height } = getComputedStyle(el);
      Object.assign(img.style, { width, height });
      if (src) img.src = src;
      its.replaceWith(img);
    }
    const style = its.getAttribute("style");
    if (style?.includes("url("))
      its.setAttribute("style", await filled(style, document.baseURI));
  });
  await Promise.all(waits);
  return body;
};

/** The picture as a `data:` address, or null when there can be none. `still`
 * says whether it is wanted yet: asked before each part that takes time. */
export async function picture(still) {
  await document.fonts.ready;
  const inUse = used();
  const css = [];
  for (const rule of rules())
    if (!rule.font) css.push(await filled(rule.text, rule.base));
    else if (inUse(rule)) css.push(await filled(rule.text, rule.base));
  // Drawn at its very beginning, what fades in would not be there yet.
  css.push(
    "*,*::before,*::after{animation:none!important;transition:none!important}",
  );
  if (!still()) return null;
  const body = await copy();
  if (!body || !still()) return null;
  const { innerWidth: w, innerHeight: h } = window;
  const root = document.documentElement;
  const html = document.createElement("html");
  // `:root` and `rem` are of the drawing itself in there.
  const NS = "http://www.w3.org/2000/svg";
  const svg = document.createElementNS(NS, "svg");
  for (const a of root.attributes)
    if (/^(class|dir|data-.*)$/.test(a.name)) svg.setAttribute(a.name, a.value);
  for (const a of root.attributes) html.setAttribute(a.name, a.value);
  svg.setAttribute("width", w);
  svg.setAttribute("height", h);
  svg.style.fontSize = getComputedStyle(root).fontSize;
  const style = document.createElement("style");
  style.textContent = css.join("\n");
  html.append(style, body);
  Object.assign(html.style, {
    display: "block",
    minHeight: `${h}px`,
    // The body's is behind the whole page, when the page has none.
    background: [root, document.body]
      .map((el) => getComputedStyle(el).backgroundColor)
      .find((c) => !/^(transparent|rgba\(0, 0, 0, 0\))$/.test(c)),
    translate: `${-scrollX}px ${-scrollY}px`,
  });
  const all = document.createElementNS(NS, "foreignObject");
  all.setAttribute("width", "100%");
  all.setAttribute("height", "100%");
  all.append(html);
  svg.append(all);
  const text = new XMLSerializer().serializeToString(svg);
  const image = new Image();
  image.src = `data:image/svg+xml;charset=utf-8,${encodeURIComponent(text)}`;
  await image.decode();
  if (!still()) return null;
  const canvas = document.createElement("canvas");
  canvas.width = Math.min(WIDTH, w);
  canvas.height = Math.round((canvas.width * h) / w);
  const pen = canvas.getContext("2d");
  pen.fillStyle = "#fff";
  pen.fillRect(0, 0, canvas.width, canvas.height);
  pen.drawImage(image, 0, 0, canvas.width, canvas.height);
  return canvas.toDataURL("image/webp", 0.8);
}
