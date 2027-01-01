// What the code of an operation has: `atom:base` says what the arguments are.
import { begin, records } from "atom:base"

export default ({ call, log, about, given }) => {
  const { ask, fail, run } = begin(call, log, true)
  const context = Object.freeze({
    db: records(about.models, ask, (of, some) => ({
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
    })),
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
    fail,
  })
  return run(context, given)
}
