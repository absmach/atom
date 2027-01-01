// What Atom gives the operations of this app. Written from the schema and
// proton.toml: do not edit it.
//
//   import type { Operation } from "./atom"
//   export const reserve: Operation<"Item.reserve"> = async ({ db, target, caller, fail }, input) => { … }
//
// An operation runs in one transaction, as its caller: all that it writes
// lasts, or none. It may run again from its start, so it keeps nothing outside
// `db`. Wait for each read and write (`await`), one after another. Every
// number is a bigint: 1n.

/** The id of a record. */
export type Id = string

/** Another value for a number, or how much to add to the one it holds. */
export type Change = bigint | { add: bigint }

export interface Filter<F> {
  field: F
  op: "eq" | "ne" | "lt" | "le" | "gt" | "ge" | "in" | "is_null" | "not_null"
  value?: string | bigint | boolean
  /** For `in`. */
  values?: (string | bigint | boolean)[]
}

/** Of JSON, only whether there is any. */
export interface Present<F> {
  field: F
  op: "is_null" | "not_null"
}

/** Which records. All of them without it. */
export interface Matching<F, Json = never> {
  /** All of them hold. */
  filters?: (Filter<F> | Present<Json>)[]
  /** Words to find in the fields marked `@search`. */
  search?: string
}

export interface List<F, Json = never> extends Matching<F, Json> {
  sort?: { field: F; desc?: boolean }
  /** At most 1000; 50 without it. */
  limit?: bigint | number
  /** Where the page before ended: its last record's value of the sort, and id. */
  after?: { sort?: string | bigint | boolean | null; id: Id }
}

/** The fields that hold numbers. A time is one too, but has no sum and no average. */
type Numbers<M> = { [K in keyof M]-?: NonNullable<M[K]> extends bigint ? K : never }[keyof M] & string

/** What to add up, in the groups `by`: one group of all without it. */
export interface Summary<F, N, Json, B extends F, S extends N, A extends N, L extends N, H extends N>
  extends Matching<F, Json> {
  by?: B[]
  sum?: S[]
  avg?: A[]
  min?: L[]
  max?: H[]
  sort?: {
    field: "count" | B | `sum.${S & string}` | `avg.${A & string}` | `min.${L & string}` | `max.${H & string}`
    desc?: boolean
  }
  limit?: bigint | number
}

/** What there is of `M` with the same `by`. A sum is null where there is nothing to add up. */
export interface Group<M, B extends keyof M, S extends string, A extends string, L extends string, H extends string> {
  by: Pick<M, B>
  count: bigint
  sum: Record<S, bigint | null>
  avg: Record<A, number | null>
  min: Record<L, bigint | null>
  max: Record<H, bigint | null>
}

/** A model that counts its writes takes the revision you read with each change. */
export type Counted = [revision: bigint]
/** A model without a `@revision` takes none. A caller's `revision` is Atom's own. */
export type Uncounted = []

/**
 * The records of a model, as the caller may read and write them. `Json` names
 * its fields of JSON, and `Kinds` those that only say what kind of caller
 * another field names: neither is sorted on.
 */
export interface Records<
  M,
  New,
  Values,
  Revision extends Counted | Uncounted,
  Sets extends string,
  Json = never,
  Kinds = never,
> {
  /** The record. One that is not there, or not the caller's to read, ends the operation. */
  get(id: Id): Promise<M>
  list(of?: List<Exclude<keyof M & string, Json | Kinds>, Json>): Promise<M[]>
  /** Whether there is any that the caller may read. It stops at the first. */
  exists(of?: Matching<Exclude<keyof M & string, Json | Kinds>, Json>): Promise<boolean>
  /**
   * How many the caller may read, with what the operation wrote. What is hidden from the caller is
   * not counted: for a limit over all records, keep the number in one that the operation writes.
   */
  count(of?: Matching<Exclude<keyof M & string, Json | Kinds>, Json>): Promise<bigint>
  /** Those the caller may read, in groups: how many of each, and the sums, averages and ends asked for. */
  summary<
    B extends Exclude<keyof M & string, Json | Kinds> = never,
    S extends Numbers<M> = never,
    A extends Numbers<M> = never,
    L extends Numbers<M> = never,
    H extends Numbers<M> = never,
  >(
    of?: Summary<Exclude<keyof M & string, Json | Kinds>, Numbers<M>, Json, B, S, A, L, H>,
  ): Promise<Group<M, B, S, A, L, H>[]>
  /**
   * Hold the record until the operation ends. When two hold the same one at once, the second runs
   * again after the first, on what that left: for a limit over several records, such as three loans
   * for each member. It keeps out nobody who does not hold it too. Callers may hold what they may
   * read, and themselves. One that is not there ends the operation.
   */
  hold(id: Id): Promise<void>
  /** Its id. */
  create(values: New): Promise<Id>
  update(id: Id, values: Values, ...revision: Revision): Promise<void>
  delete(id: Id, ...revision: Revision): Promise<void>
  addMember(id: Id, field: Sets, member: Id, ...revision: Revision): Promise<void>
  removeMember(id: Id, field: Sets, member: Id, ...revision: Revision): Promise<void>
}

/**
 * The jobs that proton.toml declares. One starts on the operation's own record, or one it read or
 * wrote, and runs after the operation: not at all if nothing of that lasts. A record has one job of
 * a name: to start it again is to move it.
 */
export interface Jobs {
  /** Run `job` on the record as soon as the operation has ended. */
  enqueue(job: Job, id: Id): Promise<void>
  /** Run `job` on the record at this time, in seconds since 1970. */
  schedule(job: Job, id: Id, at: bigint | number): Promise<void>
}

export interface Context {
  db: Db
  /** The record the operation was called on. */
  target: Id
  caller: { id: Id }
  tenant: Id | null
  /** `Item.reserve` */
  operation: string
  /** The time of this run, in seconds since 1970. */
  now: bigint
  jobs: Jobs
  /** What the environment says of `[settings]` in proton.toml. No secrets. */
  settings: Settings
  /** Say no: the caller reads why, and nothing of the operation lasts. */
  fail(why: string): never
}

/**
 * The code of an operation. It answers with the `result` that proton.toml declares. A record in it
 * is one that the code read or wrote, by its id.
 */
export type Operation<Name extends keyof Operations> = (
  context: Context,
  input: Operations[Name],
) => Promise<Results[Name]>

declare global {
  /** To Atom's log. */
  const console: { log(...of: unknown[]): void; error(...of: unknown[]): void }
}

/** What each operation takes. */
export interface Operations {
  "LoanRequest.approve": {
    note?: string | null
  }
  "LoanRequest.refuse": {
    note: string
  }
  "Company.mark_overdue": {
  }
}

/** What each operation answers with. */
export interface Results {
  "LoanRequest.approve": Id
  "LoanRequest.refuse": Id
  "Company.mark_overdue": bigint
}

/** The settings proton.toml declares. */
export interface Settings {
}

/** The jobs proton.toml declares. */
export type Job = "mark_overdue"

export interface Db {
  Human: Records<Human, never, HumanValues, Uncounted, never>
  Device: Records<Device, never, DeviceValues, Uncounted, never>
  ServiceAccount: Records<ServiceAccount, never, ServiceAccountValues, Uncounted, never>
  Workload: Records<Workload, never, WorkloadValues, Uncounted, never>
  Application: Records<Application, never, ApplicationValues, Uncounted, never>
  Agent: Records<Agent, never, AgentValues, Uncounted, never>
  Company: Records<Company, never, CompanyValues, Uncounted, never>
  Item: Records<Item, NewItem, ItemValues, Counted, never>
  Loan: Records<Loan, NewLoan, LoanValues, Counted, never>
  LoanRequest: Records<LoanRequest, NewLoanRequest, LoanRequestValues, Counted, never>
  File: Records<File, NewFile, FileValues, Uncounted, never>
}

export interface Human {
  id: Id
  name: string
  status: "active" | "inactive" | "suspended"
  managed_by: string | null
  alias: string | null
  external_id: string | null
  revision: bigint
  tenant: Id | null
}

export interface HumanValues {
  name?: string
  alias?: string | null
  external_id?: string | null
}

export interface Device {
  id: Id
  name: string
  status: "active" | "inactive" | "suspended"
  managed_by: string | null
  alias: string | null
  external_id: string | null
  revision: bigint
  tenant: Id | null
}

export interface DeviceValues {
  name?: string
  alias?: string | null
  external_id?: string | null
}

export interface ServiceAccount {
  id: Id
  name: string
  status: "active" | "inactive" | "suspended"
  managed_by: string | null
  alias: string | null
  external_id: string | null
  revision: bigint
  tenant: Id | null
}

export interface ServiceAccountValues {
  name?: string
  alias?: string | null
  external_id?: string | null
}

export interface Workload {
  id: Id
  name: string
  status: "active" | "inactive" | "suspended"
  managed_by: string | null
  alias: string | null
  external_id: string | null
  revision: bigint
  tenant: Id | null
}

export interface WorkloadValues {
  name?: string
  alias?: string | null
  external_id?: string | null
}

export interface Application {
  id: Id
  name: string
  status: "active" | "inactive" | "suspended"
  managed_by: string | null
  alias: string | null
  external_id: string | null
  revision: bigint
  tenant: Id | null
}

export interface ApplicationValues {
  name?: string
  alias?: string | null
  external_id?: string | null
}

export interface Agent {
  id: Id
  name: string
  status: "active" | "inactive" | "suspended"
  managed_by: string | null
  alias: string | null
  external_id: string | null
  revision: bigint
  tenant: Id | null
}

export interface AgentValues {
  name?: string
  alias?: string | null
  external_id?: string | null
}

export interface Company {
  id: Id
  name: string
  time_zone: string | null
  alias: string | null
  status: "active" | "inactive" | "frozen" | "deleted"
  managed_by: string | null
}

export interface CompanyValues {
  name?: string
  time_zone?: string | null
  alias?: string | null
}

export interface Item {
  id: Id
  category: string
  company: Id
  condition: "new" | "good" | "worn" | "damaged"
  name: string
  notes: string | null
  serialNumber: string
  timesLent: bigint
  version: bigint
}

export interface NewItem {
  category: string
  condition?: "new" | "good" | "worn" | "damaged"
  name: string
  notes?: string | null
  serialNumber: string
  timesLent?: bigint
}

export interface ItemValues {
  category?: string
  condition?: "new" | "good" | "worn" | "damaged"
  name?: string
  notes?: string | null
  serialNumber?: string
  timesLent?: Change
}

export interface Loan {
  id: Id
  company: Id
  from: bigint
  item: Id
  overdue: boolean
  request: Id
  returnedAt: bigint | null
  until: bigint
  version: bigint
}

export interface NewLoan {
  from: bigint
  item: Id
  overdue?: boolean
  request: Id
  returnedAt?: bigint | null
  until: bigint
}

export interface LoanValues {
  from?: bigint
  item?: Id
  overdue?: boolean
  request?: Id
  returnedAt?: bigint | null
  until?: bigint
}

export interface LoanRequest {
  id: Id
  borrower: Id
  company: Id
  createdAt: bigint
  decidedAt: bigint | null
  decidedBy: Id | null
  from: bigint
  item: Id
  note: string | null
  reason: string
  status: "waiting" | "approved" | "refused"
  until: bigint
  version: bigint
}

export interface NewLoanRequest {
  borrower: Id
  decidedAt?: bigint | null
  decidedBy?: Id | null
  from: bigint
  item: Id
  note?: string | null
  reason: string
  status?: "waiting" | "approved" | "refused"
  until: bigint
}

export interface LoanRequestValues {
  borrower?: Id
  decidedAt?: bigint | null
  decidedBy?: Id | null
  from?: Change
  item?: Id
  note?: string | null
  reason?: string
  status?: "waiting" | "approved" | "refused"
  until?: Change
}

export interface File {
  id: Id
  alias: string | null
  name: string | null
  public: boolean
  tenant: Id | null
}

export interface NewFile {
  alias?: string | null
  name?: string | null
  public: boolean
}

export interface FileValues {
  alias?: string | null
  name?: string | null
  public?: boolean
}
