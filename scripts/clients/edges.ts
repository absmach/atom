// What the typed client must not change or leave out: run by ../clients.mjs.

import assert from "node:assert/strict"
import { type AtomError, connect, type Read } from "./atom.ts"

const url = process.argv[2]!
const { token } = await connect({ url }).signIn("Ana", "atom-development")
const shops = await connect({ url, token }).tenants()
assert.equal(new Set(shops.map((s) => s.id)).size, 121)
const atom = connect({ url, token, tenant: shops[0]!.id })

// Whole numbers next to each other that a `number` does not tell apart.
const prices = [1n, 2n, 3n].map((n) => 2n ** 53n + n)
for (const price of prices) await atom.create("Item", { name: `Dear ${price}`, price, stock: 1 })
const seen: Read<"Item">[] = []
const dear = { where: { price: { gt: 2n ** 53n } }, sort: { field: "price" }, limit: 1 } as const
for await (const item of atom.all("Item", dear)) {
  seen.push(item)
  assert(seen.length <= prices.length, "a page came again")
}
assert.deepEqual(seen.map((i) => BigInt(i.price)), prices)
const { items: same } = await atom.list("Item", { where: { price: prices[0]! } })
assert.deepEqual(same.map((i) => i.id), [seen[0]!.id])

// What a row's buttons need comes with the list, as a check of each says it.
const buttons = ["update", "delete"] as const
const rows = await atom.list("Item", { fields: ["name"], actions: [...buttons] })
for (const { id } of rows.items) {
  const may = await Promise.all(buttons.map((a) => atom.check("Item", id, a)))
  assert.deepEqual(rows.allowed[id], buttons.filter((_, i) => may[i]))
}

const silent = await atom.list("Item", { fields: ["name"], actions: [] })
assert.deepEqual(silent.allowed, Object.fromEntries(silent.items.map(({ id }) => [id, []])))

const { items } = await atom.list("Reservation", { fields: ["item.name"], limit: 1 })
assert.equal(items[0]!["item.name"], "Lamp")
// Two people on one browser, which has one cookie for all of its pages.
let cookie = ""
let reloads = 0
Object.assign(globalThis, { location: { reload: () => reloads++ } })
const browser: typeof fetch = async (to, init) => {
  const headers = { ...(init?.headers as Record<string, string>), cookie, origin: url }
  const answer = await fetch(to, { ...init, headers })
  const set = answer.headers.getSetCookie().find((c) => c.startsWith("atom_token="))
  if (set) cookie = set.split(";")[0]!
  return answer
}
// From before the page: a sign-in with this client would be the page's own.
const bens = await connect({ url }).signIn("Ben", "atom-development")
const page = connect({ url, tenant: shops[0]!.id, fetch: browser })
await page.signIn("Ana", "atom-development")
const { id: mine } = await page.create("Item", { name: "Ana's", price: 1, stock: 1 })
// Ben signs in in another tab.
cookie = `atom_token=${bens.token}`
const read = { revision: 1 }
for (const write of [
  () => page.update("Item", mine, { name: "Ben's" }, read),
  () => page.delete("Item", mine, read),
]) {
  const refused = await write().catch((e: AtomError) => e)
  assert.equal((refused as AtomError).code, "CALLER_CHANGED")
}
assert.equal(reloads, 2)
assert.equal((await atom.get("Item", mine))?.name, "Ana's")
// Who signs in on the page itself goes on.
await page.signIn("Ben", "atom-development")
assert.equal((await page.get("Item", mine))?.name, "Ana's")
assert.equal(reloads, 2)

console.log("nothing changed, nothing left out")
