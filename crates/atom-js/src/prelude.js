// What the code of an operation has beside JavaScript itself. `call` reads and
// writes through Atom and answers [value], or [null, code, message]; `log`
// writes to Atom's log. Answers how it went, never throws.
export default (call, log, about, input) => {
  const LEAST = -(2n ** 63n)
  const MOST = 2n ** 63n - 1n

  // Atom refused a read or write. Nothing of the operation lasts then.
  class AtomError extends Error {
    constructor(code, message) {
      super(message)
      this.name = "AtomError"
      this.code = code
    }
  }
  // The operation says no.
  class Refusal extends Error {}
  let refused
  // The first read or write that failed, here or in Atom: nothing lasts then,
  // whatever the code makes of it. What is not there is an answer.
  let failed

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

  const open = new Set()
  const ask = async (says, method, ...of) => {
    if (failed) throw failed.error
    const under = { says }
    open.add(under)
    try {
      const args = of.map((value, n) => plain(value === undefined ? null : value, `argument ${n + 1} of ${says}`))
      const [value, code, message] = await call(method, args)
      if (code) throw new AtomError(code, message)
      return value
    } catch (error) {
      if (!(error instanceof AtomError && error.code === "not_found")) failed ??= { error }
      throw error
    } finally {
      open.delete(under)
    }
  }

  const db = {}
  for (const model of about.models) {
    const of = (method) => (...args) => ask(`db.${model}.${method}`, method, model, ...args)
    const some = (method) => (query) => ask(`db.${model}.${method}`, method, model, query ?? {})
    db[model] = Object.freeze({
      get: of("get"),
      list: some("list"),
      exists: some("exists"),
      count: some("count"),
      summary: some("summary"),
      hold: of("hold"),
      create: of("create"),
      update: of("update"),
      delete: of("delete"),
      addMember: of("addMember"),
      removeMember: of("removeMember"),
    })
  }

  const text = (of) =>
    of.map((v) => {
      if (typeof v === "string") return v
      if (v instanceof Error) return `${v}`
      return JSON.stringify(v, (_, of) => (typeof of === "bigint" ? `${of}n` : of)) ?? String(v)
    }).join(" ").toWellFormed()
  globalThis.console = Object.freeze({
    log: (...of) => log(false, text(of)),
    error: (...of) => log(true, text(of)),
  })

  const context = Object.freeze({
    db: Object.freeze(db),
    target: about.target,
    caller: Object.freeze({ id: about.caller }),
    tenant: about.tenant,
    operation: about.operation,
    now: about.now,
    jobs: Object.freeze({
      enqueue: (job, id) => ask("jobs.enqueue", "enqueue", job, id),
      schedule: (job, id, at) => ask("jobs.schedule", "schedule", job, id, at),
    }),
    settings: Object.freeze(about.settings),
    fail: (why) => {
      refused ??= new Refusal(String(why).toWellFormed())
      throw refused
    },
  })

  const wrong = (e) => {
    if (e instanceof AtomError) return { code: e.code, message: e.message }
    return { broken: e instanceof Error ? `${e}\n${e.stack ?? ""}` : `it threw ${String(e)}` }
  }

  return async (handler) => {
    try {
      const result = await handler(context, input)
      if (refused) return { refused: refused.message }
      if (failed) return wrong(failed.error)
      if (open.size) {
        const [first] = open
        return { broken: `it answered before ${first.says} was done: write \`await\` before each read and write` }
      }
      return { result: plain(result === undefined ? null : result, "its result") }
    } catch (e) {
      if (refused) return { refused: refused.message }
      return wrong(e)
    }
  }
}
