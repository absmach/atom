// A server that does jobs for the shop with the typed client: run by
// ../clients.mjs, which adds the labels to the models.

import assert from "node:assert/strict"
import { type AtomError, connect, GiveUp } from "./atom.ts"

const url = process.argv[2]!
const signedIn = async (name: string) => {
  const atom = connect({ url })
  return atom.as((await atom.signIn(name, "atom-development")).token)
}
const ana = await signedIn("Ana")
const [shop] = await ana.tenants()
const atom = ana.in(shop!.id)
const { items } = await atom.list("Item", { where: { name: ["Chair", "Lamp"] } })

// Ana is no printer.
const refused = await ana.work({ print_label: async () => {} }).catch((e: AtomError) => e)
assert.equal((refused as AtomError).status, 403)

const stop = new AbortController()
const ben = await signedIn("Ben")
const wrong: string[] = []
let most = 0
let now = 0
const working = ben.work(
  {
    async print_label(job) {
      most = Math.max(most, ++now)
      const label = await job.atom.get("Label", job.id, { joins: ["item"] })
      await new Promise((go) => setTimeout(go, 200))
      now--
      if (label?.copies === 0) throw new GiveUp("no copies")
      const text = `${label!["item.name"]} x ${label!.copies}`
      await job.atom.update("Label", job.id, { text }, { retryKey: job.run })
    },
  },
  { atOnce: 2, signal: stop.signal, onError: (e, job) => wrong.push(`${job?.name}: ${(e as Error).message}`) },
)

const make = (item: string, copies: number) => atom.create("Label", { item, copies })
await make(items[0]!.id, 0)
const made = await Promise.all([1, 2, 3, 4].map((n) => make(items[n % 2]!.id, n)))
const until = Date.now() + 20_000
for (const [n, { id }] of made.entries()) {
  const expected = `${items[(n + 1) % 2]!.name} x ${n + 1}`
  while ((await atom.get("Label", id))?.text !== expected) {
    assert(Date.now() < until, `no ${expected}`)
    await new Promise((go) => setTimeout(go, 50))
  }
}
// It waits for more, and stops at once.
await new Promise((go) => setTimeout(go, 500))
const stopped = Date.now()
stop.abort()
await working
assert(Date.now() - stopped < 2000)
assert.deepEqual(wrong, ["print_label: no copies"])
assert.equal(most, 2)
console.log("4 labels printed, 1 given up")
