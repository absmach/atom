import type { Operation } from "./atom"

// Who may decide, and on which request, is in schema/app.cedar. That two loans
// of an item never meet in time is @no_overlap on Loan.

export const approve: Operation<"LoanRequest.approve"> = async ({ db, target, caller, now, fail }, input) => {
  const request = await db.LoanRequest.get(target)
  if (request.until <= now) fail("the period asked for is over")

  // A loan that is late has a period that is over, so @no_overlap lets the
  // next one in while the item is still with the borrower.
  const late = await db.Loan.list({
    filters: [
      { field: "item", op: "eq", value: request.item },
      { field: "returnedAt", op: "is_null" },
      { field: "until", op: "le", value: now },
    ],
    limit: 1,
  })
  if (late.length > 0) fail("the item is not back from an earlier loan: mark that loan as returned first")

  const item = await db.Item.get(request.item)
  await db.LoanRequest.update(
    target,
    { status: "approved", decidedBy: caller.id, decidedAt: now, note: input.note },
    request.version,
  )
  await db.Item.update(item.id, { timesLent: { add: 1n } }, item.version)
  return db.Loan.create({
    request: target,
    item: item.id,
    from: request.from > now ? request.from : now,
    until: request.until,
  })
}

export const refuse: Operation<"LoanRequest.refuse"> = async ({ db, target, caller, now }, input) => {
  const request = await db.LoanRequest.get(target)
  await db.LoanRequest.update(
    target,
    { status: "refused", decidedBy: caller.id, decidedAt: now, note: input.note },
    request.version,
  )
  return target
}
