import type { Operation } from "./atom"

/** Take `quantity` of the item from the stock, at the price of today. */
export const reserve: Operation<"Item.reserve"> = async ({ db, target, caller, settings, fail }, input) => {
  if (input.quantity <= 0n) fail("quantity must be more than 0")
  const most = settings.APP_MAX_PER_RESERVATION
  if (input.quantity > most) fail(`at most ${most} at a time`)
  const item = await db.Item.get(target)
  if (item.stock < input.quantity) fail(`only ${item.stock} left`)

  // With the version it was read at: when someone else came first, Atom runs
  // this again on what is there now, or says that it changed.
  await db.Item.update(target, { stock: { add: -input.quantity } }, item.version)
  const total = item.price * input.quantity
  const reservation = await db.Reservation.create({
    item: target,
    owner: caller.id,
    quantity: input.quantity,
    total,
    note: input.note,
  })
  return { reservation, total, remaining: item.stock - input.quantity }
}
