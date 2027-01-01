import type { Operation } from "./atom"

/** Put what was reserved back in the stock, unless it was paid for: whether it did. */
export const release: Operation<"Reservation.release"> = async ({ db, target }) => {
  const reserved = await db.Reservation.get(target)
  if (reserved.paid) return false
  const item = await db.Item.get(reserved.item)
  await db.Item.update(item.id, { stock: { add: reserved.quantity } }, item.version)
  await db.Reservation.delete(target)
  return true
}
