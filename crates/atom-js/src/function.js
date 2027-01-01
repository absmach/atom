// What the code of a function and a hook has: `atom:base` says what the
// arguments are. `send` makes a request to another service, and the rest works
// on bytes.
import { AtomError, begin, records } from "atom:base"

// A number of Atom is a bigint, which JSON has as any other.
const json = (value) => JSON.stringify(value, (_, of) => (typeof of === "bigint" ? JSON.rawJSON(String(of)) : of))

const form = (value) =>
  Object.entries(value)
    .filter(([, of]) => of !== undefined && of !== null)
    .map((pair) => pair.map((of) => encodeURIComponent(String(of).toWellFormed())).join("="))
    .join("&")

export default ({ call, log, about, given, secrets, send, encode, decode, sha256, hmac, same }) => {
  const { ask, during, fail, run } = begin(call, log, false)

  const fetch = (url, { method, headers, body, json: value, form: fields, ...others } = {}) =>
    during("fetch", async () => {
      const [other] = Object.keys(others)
      if (other) throw new TypeError(`fetch takes no ${other}`)
      if ([body, value, fields].filter((of) => of !== undefined).length > 1) throw new TypeError("fetch sends one of body, json and form")
      const all = Object.fromEntries(Object.entries(headers ?? {}).map(([name, of]) => [name.toLowerCase(), String(of)]))
      let sent = body
      if (value !== undefined) {
        sent = json(value)
        all["content-type"] ??= "application/json"
      }
      if (fields !== undefined) {
        sent = form(fields)
        all["content-type"] ??= "application/x-www-form-urlencoded"
      }
      const bytes = typeof sent === "string" ? encode(sent.toWellFormed()) : sent
      const [answer, code, message] = await send(method ?? (sent === undefined ? "GET" : "POST"), String(url), all, bytes)
      if (code) throw new AtomError(code, message)
      const read = () => decode(answer.body)
      return Object.freeze({
        status: answer.status,
        ok: answer.status >= 200 && answer.status < 300,
        headers: Object.freeze(answer.headers),
        bytes: () => answer.body,
        text: read,
        json: () => JSON.parse(read()),
      })
    })

  const bytes = (of, as) => {
    if (of instanceof Uint8Array) return of
    if (typeof of !== "string") throw new TypeError(`${String(of)} is no text and no Uint8Array`)
    switch (as) {
      case undefined:
        return encode(of.toWellFormed())
      case "hex":
        return Uint8Array.fromHex(of)
      case "base64":
        return Uint8Array.fromBase64(of.replaceAll("-", "+").replaceAll("_", "/"))
      default:
        throw new TypeError(`bytes are written in hex or base64, not ${String(as)}`)
    }
  }

  const context = {
    caller: Object.freeze({ id: about.caller }),
    name: about.name,
    now: about.now,
    settings: Object.freeze(about.settings),
    secrets: Object.freeze(secrets),
    id: about.id,
    attempt: Number(about.attempt),
    run: (operation, target, input, of) => ask(`run(${JSON.stringify(operation)})`, "run", operation, target, input ?? {}, of?.key),
    fetch,
    crypto: Object.freeze({
      bytes,
      hex: (data) => bytes(data).toHex(),
      base64: (data) => bytes(data).toBase64(),
      sha256: (data) => sha256(bytes(data)),
      hmac: (key, data) => hmac(bytes(key), bytes(data)),
      same: (a, b) => same(bytes(a), bytes(b)),
    }),
    fail,
  }
  if (about.target === undefined) {
    // A hook is in no tenant: it names its records.
    context.db = records(about.models, ask, (of) => ({ get: of("get"), find: of("find") }))
  } else {
    context.target = about.target
    context.tenant = about.tenant
    context.db = records(about.models, ask, (of, some) => ({
      get: of("get"),
      list: some("list"),
      exists: some("exists"),
      count: some("count"),
      summary: some("summary"),
    }))
  }
  return run(Object.freeze(context), given)
}
