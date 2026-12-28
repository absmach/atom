// What Atom gives the operations of this app. Written from the schema and
// proton.toml by `proton check`: do not edit it.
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

export interface List<F, Json = never> {
  /** All of them hold. */
  filters?: (Filter<F> | Present<Json>)[]
  sort?: { field: F; desc?: boolean }
  /** At most 1000; 50 without it. */
  limit?: bigint | number
  /** Where the page before ended: its last record's value of the sort, and id. */
  after?: { sort?: string | bigint | boolean | null; id: Id }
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
  /** What the environment says of `[settings]` in proton.toml. No secrets. */
  settings: Settings
  /** Say no: the caller reads why, and nothing of the operation lasts. */
  fail(why: string): never
}

/** The code of an operation. It answers with the id of the record that proton.toml names as `result`. */
export type Operation<Name extends keyof Operations> = (
  context: Context,
  input: Operations[Name],
) => Promise<Id>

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
}

/** The settings proton.toml declares. */
export interface Settings {
}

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
  request: Id
  returnedAt: bigint | null
  until: bigint
  version: bigint
}

export interface NewLoan {
  from: bigint
  item: Id
  request: Id
  returnedAt?: bigint | null
  until: bigint
}

export interface LoanValues {
  from?: bigint
  item?: Id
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
