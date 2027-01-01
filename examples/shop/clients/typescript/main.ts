// A morning in the shop, from a program of its own. With `atom run
// examples/shop` going, and the address it prints:
//
//   node main.ts http://localhost:8080

import { AtomError, connect, type Atom, type Id } from "./atom.ts"

const url = process.argv[2] ?? "http://localhost:8080"

async function signedIn(name: string): Promise<Atom> {
  const { token } = await connect({ url }).signIn(name, "atom-development")
  const [shop] = await connect({ url, token }).tenants()
  if (!shop) throw new Error(`${name} is in no shop`)
  return connect({ url, token, tenant: shop.id })
}

/** Give an item another name. Whoever changed it meanwhile keeps what they did. */
async function rename(atom: Atom, id: Id, to: (name: string) => string): Promise<string> {
  for (;;) {
    const item = await atom.get("Item", id)
    if (!item) throw new Error("the item is gone")
    try {
      await atom.update("Item", id, { name: to(item.name) }, { revision: item.version })
      return to(item.name)
    } catch (e) {
      // Someone was faster: look again at what is there now.
      if (!(e instanceof AtomError && e.revision !== undefined)) throw e
    }
  }
}

const ana = await signedIn("Ana")
const ben = await signedIn("Ben")

// What is running out, with only what is needed of it.
const { items } = await ana.list("Item", {
  where: { stock: { lt: 10 } },
  sort: { field: "stock" },
  fields: ["name", "stock"],
})
for (const { name, stock } of items) console.log(`${name}: ${stock} left`)

const { id: mug } = await ana.create("Item", { name: "Mug", price: 900, stock: 5 })
await Promise.all([rename(ana, mug, (n) => `Blue ${n}`), rename(ana, mug, (n) => `${n}, 300 ml`)])
console.log("renamed twice at once:", (await ana.get("Item", mug))?.name)

// Ben may not write the stock, but he may reserve.
const { reservation, remaining } = await ben.execute("Item.reserve", mug, { quantity: 2 })
const made = await ben.get("Reservation", reservation, { joins: ["item"] })
console.log(`reserved ${made?.quantity} of ${made?.["item.name"]} for ${made?.total}, ${remaining} left`)

// More than there is, and more than anyone may take at once.
for (const quantity of [4, 50]) {
  const refused = await ben.execute("Item.reserve", mug, { quantity }).catch((e: AtomError) => e)
  console.log(`${quantity} more:`, refused instanceof AtomError ? refused.message : refused)
}
const forbidden = await ben.delete("Item", mug, { revision: 1 }).catch((e: AtomError) => e)
console.log("Ben deletes it:", forbidden instanceof AtomError ? forbidden.status : "done")

for await (const { id, name, stock } of ana.all("Item", { sort: { field: "name" }, limit: 2 })) {
  console.log(`${name}: ${stock}${id === mug ? " (new)" : ""}`)
}
const [all] = await ana.summary("Reservation", { sum: ["quantity", "total"] })
console.log(`${all?.count} reservations, ${all?.sum.total} in all`)
