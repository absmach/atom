// What the typed client must not change or leave out: run by ../clients.mjs.

import assert from "node:assert/strict"
import { connect, type Read } from "./atom.ts"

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

const { items } = await atom.list("Reservation", { fields: ["item.name"], limit: 1 })
assert.equal(items[0]!["item.name"], "Lamp")
console.log("nothing changed, nothing left out")
