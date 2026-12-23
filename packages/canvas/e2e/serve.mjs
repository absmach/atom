// An app on the canvas, for the tests here and to try it by hand: a copy of
// one of the apps beside this file, served by Vite behind a gateway that adds
// the canvas's half as Proton's does (`run/gateway.rs`), what reads and
// writes its files, and the sample's board to change it from.
//
//   node e2e/serve.mjs [plain|tailwind] [how long changes wait, in ms]

import {
  cpSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import http from "node:http";
import net from "node:net";
import { dirname, join, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import tailwindcss from "@tailwindcss/vite";
import react from "@vitejs/plugin-react";
import { createServer } from "vite";
import { versionOf } from "../src/jsx/edit.js";

const here = dirname(fileURLToPath(import.meta.url));
export const TOKEN = "e2e0123456789abc";

export const listen = (server) =>
  new Promise((done) =>
    server.listen(0, "127.0.0.1", () => done(server.address().port)),
  );
export const read = (stream) =>
  new Promise((done, fail) => {
    const all = [];
    stream.on("data", (d) => all.push(d));
    stream.on("end", () => done(Buffer.concat(all).toString()));
    stream.on("error", fail);
  });

/** Say in a module which text of its file it is, as Vite's map has it. */
const versioned = (code) => {
  const map = /sourceMappingURL=data:application\/json;base64,(\S+)/.exec(code);
  if (!map) return code;
  const [text] = JSON.parse(Buffer.from(map[1], "base64")).sourcesContent ?? [];
  return text == null
    ? code
    : code.replace(/(_jsxFileName = "[^"\n]*)"/, `$1?v=${versionOf(text)}"`);
};

/** The sample's board. */
export async function sample(cacheDir) {
  const board = await createServer({
    root: join(here, "../sample"),
    configFile: false,
    logLevel: "error",
    cacheDir,
    server: { host: "127.0.0.1", port: 0 },
  });
  await board.listen();
  return board;
}

/** With a `pause`, changes wait for it, as drafts over the pages. */
export async function serve(app, pause) {
  // Beside this file, so that it finds the packages.
  const root = mkdtempSync(join(here, `.${app}-`));
  cpSync(join(here, app), root, { recursive: true });
  const vite = await createServer({
    root,
    configFile: false,
    logLevel: "error",
    cacheDir: join(root, ".vite"),
    plugins: [react(), ...(app === "tailwind" ? [tailwindcss()] : [])],
    server: { host: "127.0.0.1", port: 0 },
  });
  await vite.listen();
  const inner = vite.httpServer.address().port;

  const gateway = http.createServer((req, res) => {
    const half = /^\/__canvas\/(\w+)\.js$/.exec(req.url);
    if (half) {
      res.setHeader("content-type", "text/javascript");
      res.end(readFileSync(join(here, `../src/page/${half[1]}.js`)));
      return;
    }
    const {
      "accept-encoding": _,
      "if-none-match": __,
      ...headers
    } = req.headers;
    const on = http.request(
      {
        host: "127.0.0.1",
        port: inner,
        path: req.url,
        method: req.method,
        headers,
      },
      async (out) => {
        const html = out.headers["content-type"]?.includes("text/html");
        const runtime = req.url.includes("jsx-dev-runtime");
        const own = /\.[jt]sx(\?|$)/.test(req.url);
        if (!html && !runtime && !own) {
          res.writeHead(out.statusCode, out.headers);
          out.pipe(res);
          return;
        }
        const text = await read(out);
        const { "content-length": ___, ...rest } = out.headers;
        res.writeHead(out.statusCode, rest);
        res.end(
          html
            ? text.replace(
                "<head>",
                `<head><script type="module" src="/__canvas/index.js" data-atom-canvas data-token="${TOKEN}" data-root="${root}/"></script>`,
              )
            : own
              ? versioned(text)
              : text.replace(
                  /export default ([\s\S]*?);?\s*$/,
                  "const __atom = $1;\nexport default (globalThis.__atomCanvasMarks?.(__atom) ?? __atom);\n",
                ),
        );
      },
    );
    on.on("error", () => res.writeHead(502).end());
    req.pipe(on);
  });
  gateway.on("upgrade", (req, socket, head) => {
    const to = net.connect(inner, "127.0.0.1", () => {
      const lines = Object.entries(req.headers).map(([k, v]) => `${k}: ${v}`);
      to.write(
        `${req.method} ${req.url} HTTP/1.1\r\n${lines.join("\r\n")}\r\n\r\n`,
      );
      to.write(head);
      socket.pipe(to).pipe(socket);
    });
    for (const s of [to, socket])
      s.on("error", () => {
        to.destroy();
        socket.destroy();
      });
  });
  const outer = await listen(gateway);

  // What a host keeps: the files, and what can be undone.
  const past = [];
  const future = [];
  /** The files of each write. */
  const writes = [];
  const place = (at) => {
    const file = resolve(root, at.replace(/:\d+:\d+$/, ""));
    if (relative(root, file).startsWith("..")) throw new Error("not the app's");
    return file;
  };
  const kept = (file) => ({
    file: relative(root, file),
    undoable: past.length,
    redoable: future.length,
  });
  const step = (from, to, was, is) => {
    const c = from.pop();
    if (!c) throw new Error("there is nothing to undo or do again");
    if (readFileSync(c.file, "utf8") !== c[was])
      throw new Error("it changed since");
    writeFileSync(c.file, c[is]);
    to.push(c);
    return kept(c.file);
  };
  const files = http.createServer(async (req, res) => {
    const url = new URL(req.url, "http://x");
    res.setHeader("access-control-allow-origin", "*");
    res.setHeader("content-type", "application/json");
    try {
      const body = req.method === "POST" ? JSON.parse(await read(req)) : null;
      const answer = {
        "/source": () => {
          const file = place(url.searchParams.get("at"));
          return {
            file: relative(root, file),
            text: readFileSync(file, "utf8"),
          };
        },
        "/edit": () => {
          const says = new Map();
          for (const { at, before, after } of body) {
            const file = place(at);
            if ((says.get(file) ?? readFileSync(file, "utf8")) !== before) {
              res.statusCode = 409;
              return { error: "it changed since it was read" };
            }
            says.set(file, after);
          }
          for (const [file, text] of says) writeFileSync(file, text);
          writes.push([...says.keys()].map((file) => relative(root, file)));
          for (const { at, before, after } of body)
            past.push({ file: place(at), before, after });
          future.length = 0;
          return kept(place(body.at(-1).at));
        },
        // A host reads the stylesheet with care; here each value ends at `;`.
        "/theme": () => {
          const file = join(root, "src/theme.css");
          const before = readFileSync(file, "utf8");
          let after = before;
          for (const [name, value] of Object.entries(body))
            after = after.replace(
              new RegExp(`(${name}:\\s*)[^;]+`),
              (_, at) => at + value,
            );
          if (after === before) throw new Error("the theme has none of these");
          writeFileSync(file, after);
          past.push({ file, before, after });
          future.length = 0;
          return kept(file);
        },
        "/undo": () => step(past, future, "after", "before"),
        "/redo": () => step(future, past, "before", "after"),
      }[url.pathname]();
      res.end(JSON.stringify(answer));
    } catch (e) {
      res.statusCode = 400;
      res.end(JSON.stringify({ error: e.message }));
    }
  });
  const edit = await listen(files);

  const board = await sample(join(root, ".vite-board"));
  const q = new URLSearchParams({
    token: TOKEN,
    size: "1000x700",
    edit: `http://127.0.0.1:${edit}`,
    styling: app === "tailwind" ? "classes" : "style",
    ...(pause ? { pause } : {}),
    tiles: JSON.stringify([
      ["home", "Home", `http://127.0.0.1:${outer}/`],
      ["other", "Other", `http://127.0.0.1:${outer}/#other`],
    ]),
  });
  return {
    root,
    writes,
    url: `http://127.0.0.1:${board.httpServer.address().port}/?${q}`,
    async close() {
      gateway.closeAllConnections();
      gateway.close();
      files.closeAllConnections();
      files.close();
      await Promise.all([vite.close(), board.close()]);
      rmSync(root, { recursive: true, force: true });
    },
  };
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const s = await serve(process.argv[2] ?? "plain", process.argv[3]);
  console.log(`${s.url}\nIts files are in ${s.root}. Ctrl+C ends it.`);
  process.on("SIGINT", async () => {
    await s.close();
    process.exit(0);
  });
}
