// What the code of an app has beside JavaScript itself, in an operation, a
// function and a hook alike. `call` asks Atom and answers [value], or
// [null, code, message]; `log` writes to Atom's log.

const LEAST = -(2n ** 63n)
const MOST = 2n ** 63n - 1n

// Atom, or another service, did not do what the code asked.
export class AtomError extends Error {
  constructor(code, message) {
    super(message)
    this.name = "AtomError"
    this.code = code
  }
}
// The code says no.
class Refusal extends Error {}

// A value as Atom takes it: a whole number has 64 bits, and text no half of
// a character. Whether a field takes a fraction is for Atom to say.
const plain = (value, name) => {
  switch (typeof value) {
    case "bigint":
      if (value < LEAST || value > MOST) throw new AtomError("invalid", `${name} is beyond 64 bits`)
      return value
    case "number":
      if (Number.isSafeInteger(value)) return BigInt(value)
      if (Number.isInteger(value) && Math.abs(value) < 2 ** 63) throw new AtomError("invalid", `${name} is ${value}, which a number rounds: use a bigint`)
      if (!Number.isFinite(value)) throw new AtomError("invalid", `${name} is ${value}`)
      return value
    case "string":
      return value.toWellFormed()
    case "boolean":
    case "undefined":
      return value
    case "object":
      if (value === null) return null
      if (Array.isArray(value)) return value.map((of, n) => plain(of, `${name}[${n}]`))
      return Object.fromEntries(
        Object.entries(value)
          .filter(([, of]) => of !== undefined)
          .map(([key, of]) => [key.toWellFormed(), plain(of, key)]),
      )
    default:
      throw new TypeError(`${name} is a ${typeof value}`)
  }
}

const text = (of) =>
  of.map((v) => {
    if (typeof v === "string") return v
    if (v instanceof Error) return `${v}`
    return JSON.stringify(v, (_, of) => (typeof of === "bigint" ? `${of}n` : of)) ?? String(v)
  }).join(" ").toWellFormed()

const wrong = (e) => {
  if (e instanceof AtomError) return { code: e.code, message: e.message }
  return { broken: e instanceof Error ? `${e}\n${e.stack ?? ""}` : `it threw ${String(e)}` }
}

// With `whole`, the first thing that fails ends the code, whatever it makes of
// it: nothing of a transaction lasts then. What is not there is an answer.
export const begin = (call, log, whole) => {
  globalThis.console = Object.freeze({
    log: (...of) => log(false, text(of)),
    error: (...of) => log(true, text(of)),
  })
  let refused
  let failed
  const open = new Set()

  // `work`, which the code calls `says` and has to wait for.
  const during = async (says, work) => {
    if (failed) throw failed.error
    const under = { says }
    open.add(under)
    try {
      return await work()
    } catch (error) {
      if (whole && !(error instanceof AtomError && error.code === "not_found")) failed ??= { error }
      throw error
    } finally {
      open.delete(under)
    }
  }

  const ask = (says, method, ...of) =>
    during(says, async () => {
      const args = of.map((value, n) => plain(value === undefined ? null : value, `argument ${n + 1} of ${says}`))
      const [value, code, message] = await call(method, args)
      if (code) throw new AtomError(code, message)
      return value
    })

  const fail = (why) => {
    refused ??= new Refusal(String(why).toWellFormed())
    throw refused
  }

  // Run a handler on what it is given. Answers how it went, never throws.
  const run = (context, given) => async (handler) => {
    try {
      const result = await handler(context, given)
      if (refused) return { refused: refused.message }
      if (failed) return wrong(failed.error)
      if (open.size) {
        const [first] = open
        return { broken: `it answered before ${first.says} was done: write \`await\` before each such call` }
      }
      return { result: plain(result === undefined ? null : result, "its result") }
    } catch (e) {
      if (refused) return { refused: refused.message }
      return wrong(e)
    }
  }

  return { ask, during, fail, run }
}

// For each of `models`, what `methods` makes of an `of(method)`, which asks for
// one of its records, and of a `some(method)`, which asks for those of a query.
export const records = (models, ask, methods) =>
  Object.freeze(
    Object.fromEntries(
      models.map((model) => {
        const of = (method) => (...args) => ask(`db.${model}.${method}`, method, model, ...args)
        const some = (method) => (query) => ask(`db.${model}.${method}`, method, model, query ?? {})
        return [model, Object.freeze(methods(of, some))]
      }),
    ),
  )
