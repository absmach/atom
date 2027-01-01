// What the TypeScript client lets a program write, and what it must refuse:
// checked, and never run, by types.mjs. The app is examples/lending.

import { connect } from "./atom.ts"

const atom = connect({ url: "" })

const { items } = await atom.list("Loan", {
  where: { until: { lt: 5 }, "item.name": "Lamp", returnedAt: null },
  sort: { field: "until", desc: true },
  fields: ["from", "item.serialNumber"],
})
export const later: number = items[0]!.from + 1
export const serial: string | null = items[0]!["item.serialNumber"]

const [group] = await atom.summary("Loan", {
  by: ["item.category"],
  sum: ["item.timesLent"],
  min: ["until"],
  sort: { field: "min.until" },
})
export const category: string | null = group!.by["item.category"]
export const first: number | null = group!.min.until
export const lent: number | bigint | null = group!.sum["item.timesLent"]
// @ts-expect-error a sum may be beyond what a number holds
export const rounded: number | null = group!.sum["item.timesLent"]
// @ts-expect-error not asked for
export const last = group!.max

const page = await atom.list("Item", { fields: ["name"], sets: ["tags"], actions: ["update"] })
export const tags: string[] | null = page.items[0]!.tags
export const may: boolean = page.allowed[page.items[0]!.id]!.includes("update")
const { items: all } = await atom.list("Item")
// @ts-expect-error not asked for
export const none = all[0]!.tags
// @ts-expect-error no set of the model
await atom.list("Item", { sets: ["name"] })
// @ts-expect-error no action of the model
await atom.list("Item", { actions: ["approve"] })
await atom.list("Item", { actions: ["read.name", "read.tags", "update.tags"] })
// @ts-expect-error no field of the model
await atom.list("Item", { actions: ["read.nothing"] })

const at = { revision: 1 }
await atom.update("Item", "id", { timesLent: { add: 1 }, notes: null }, at)
await atom.update("Loan", "id", { returnedAt: 5 }, at)
// @ts-expect-error it may be empty, and nothing is added to that
await atom.update("Loan", "id", { returnedAt: { add: 1 } }, at)
// @ts-expect-error the end of a time that must not overlap another
await atom.update("Loan", "id", { until: { add: 1 } }, at)
// @ts-expect-error a new record holds nothing to add to
await atom.create("Item", { name: "a", category: "b", serialNumber: "c", timesLent: { add: 1 } })
// @ts-expect-error a field of another model
await atom.list("Loan", { fields: ["serialNumber"] })
// @ts-expect-error a field of another model
await atom.list("Loan", { where: { serialNumber: "c" } })
// @ts-expect-error a list is sorted by the record's own fields
await atom.list("Loan", { sort: { field: "item.name" } })
// @ts-expect-error times are not added up
await atom.summary("Loan", { sum: ["until"] })
// @ts-expect-error text has no least
await atom.summary("Item", { min: ["name"] })
// @ts-expect-error not worked out
await atom.summary("Loan", { min: ["until"], sort: { field: "max.until" } })

// A job for a server, and not one that Atom runs.
await atom.work({
  async photograph(job) {
    const name: "photograph" = job.name
    const item = await job.atom.get("Item", job.id)
    await job.atom.update("Item", job.id, { notes: name }, { revision: item!.version, retryKey: job.run })
  },
})
// @ts-expect-error Atom runs it
await atom.work({ mark_overdue: async () => {} })
