import type { Operation } from "./atom"

const AT_ONCE = 50

/** Mark the loans whose period is over and that are not back: how many. */
export const markOverdue: Operation<"Company.mark_overdue"> = async ({ db, jobs, target, now }) => {
  const late = await db.Loan.list({
    filters: [
      { field: "returnedAt", op: "is_null" },
      { field: "overdue", op: "eq", value: false },
      { field: "until", op: "le", value: now },
    ],
    limit: AT_ONCE,
  })
  for (const loan of late) await db.Loan.update(loan.id, { overdue: true }, loan.version)
  // One run makes at most 100 writes. The rest are for the next, which starts
  // when this one is done.
  if (late.length === AT_ONCE) await jobs.enqueue("mark_overdue", target)
  return BigInt(late.length)
}
