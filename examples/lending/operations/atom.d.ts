// What Atom gives the code of this app. Written from the schema and
// proton.toml: do not edit it.
//
//   import type { Operation } from "./atom"
//   export const reserve: Operation<"Item.reserve"> = async ({ db, target, caller, fail }, input) => { … }
//
// An operation runs in one transaction, as its caller: all that it writes
// lasts, or none. It may run again from its start, so it keeps nothing outside
// `db`. Wait for each read and write (`await`), one after another. Every
// number of a record is a bigint: 1n.
//
// A function (AppFunction) and a hook (Hook) call other services with `fetch`.
// They have no transaction: each read is one of its own, and they write
// through operations, with `run`.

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
 * The records of a model, as the caller may read them. `Json` names its fields of JSON, and
 * `Kinds` those that only say what kind of caller another field names: neither is sorted on.
 */
export interface Reads<M, Json = never, Kinds = never> {
  /** The record. One that is not there, or not the caller's to read, ends the code. */
  get(id: Id): Promise<M>
  list(of?: List<Exclude<keyof M & string, Json | Kinds>, Json>): Promise<M[]>
  /** Whether there is any that the caller may read. It stops at the first. */
  exists(of?: Matching<Exclude<keyof M & string, Json | Kinds>, Json>): Promise<boolean>
  /**
   * How many the caller may read, in an operation with what it wrote. What is hidden from the caller is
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
}

/** The records of a model, as an operation reads and writes them. */
export interface Records<
  M,
  New,
  Values,
  Revision extends Counted | Uncounted,
  Sets extends string,
  Json = never,
  Kinds = never,
> extends Reads<M, Json, Kinds> {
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

/** A request to another service, with one of `body`, `json` and `form`, or without. */
export interface Sends {
  /** GET, or POST with something to send, unless it says another. */
  method?: "GET" | "HEAD" | "POST" | "PUT" | "PATCH" | "DELETE"
  headers?: Record<string, string>
  body?: string | Uint8Array
  /** Sent as JSON. A bigint is a number there. */
  json?: unknown
  /** Sent as a form is. */
  form?: Record<string, string | number | bigint | boolean>
}

/** What another service answered, whatever its status. */
export interface Answered {
  status: number
  /** Whether the status is 200 to 299. */
  ok: boolean
  /** By their names in lower case. */
  headers: Record<string, string>
  text(): string
  // biome-ignore lint/suspicious/noExplicitAny: only the service knows.
  json(): any
  bytes(): Uint8Array
}

export interface Crypto {
  /** The bytes of a text, or those that it writes in hex or base64. */
  bytes(text: string, as?: "hex" | "base64"): Uint8Array
  hex(data: string | Uint8Array): string
  base64(data: string | Uint8Array): string
  sha256(data: string | Uint8Array): Uint8Array
  /** HMAC with SHA-256, which most services sign with. */
  hmac(key: string | Uint8Array, data: string | Uint8Array): Uint8Array
  /** Whether two texts are the same, in a time that does not tell where they differ. */
  same(a: string, b: string): boolean
}

/** What a function and a hook have. */
export interface Outer<Name extends keyof Secrets> {
  caller: { id: Id }
  /** The function or hook that runs. */
  name: string
  /** When it began, in seconds since 1970. */
  now: bigint
  /** What the environment says of `[settings]` in proton.toml. */
  settings: Settings
  /** The secrets that proton.toml gives this code. They stay out of Atom's log. */
  secrets: { readonly [Key in Secrets[Name]]: string }
  /**
   * The same each time this is tried: the run of a job has one, and so have calls of one caller
   * with one `retry_key`. Give it to a service that does a thing once for a key, such as
   * `${id}:charge`.
   */
  id: Id
  /** 1, and one more each time a job tries again. */
  attempt: number
  /**
   * Run an operation of the app, as the caller. What it writes lasts when this returns, whatever
   * becomes of the function. With a `key`, an operation that was done for it already is not done
   * again within a day, and answers as it did.
   */
  run<Of extends keyof Operations>(
    operation: Of,
    target: Id,
    input: Operations[Of],
    of?: { key?: string },
  ): Promise<Results[Of]>
  /**
   * Send a request to one of the `hosts` that proton.toml names, over HTTPS. A redirect is
   * answered and not followed. No answer in time is an error with the `code` "unreachable": the
   * service may have done it or not.
   */
  fetch(url: string, sends?: Sends): Promise<Answered>
  crypto: Crypto
  /** Say no: who called reads why. What operations have written stays. */
  fail(why: string): never
}

export interface FunctionContext<Name extends keyof Secrets> extends Outer<Name> {
  /** The app's records, as the caller may read them now. */
  db: ReadDb
  /** The record the function was called on. */
  target: Id
  tenant: Id | null
}

/** The code of a function. It answers with the `result` that proton.toml declares. */
export type AppFunction<Name extends keyof Functions> = (
  context: FunctionContext<Name>,
  input: Functions[Name],
) => Promise<FunctionResults[Name]>

/**
 * What another service sent. Nobody has checked who it is from: compare its signature with your own
 * before anything else.
 */
export interface Heard {
  /** As it was sent, for its signature. */
  body: string
  /** By their names in lower case. */
  headers: Record<string, string>
  query: Record<string, string>
}

/** The records of a model in every tenant, as the service of the hook may read them. */
export interface Finds<M, Text extends keyof M> {
  get(id: Id): Promise<M>
  /** The one whose `field` is this text, such as the number that the other service gave it. */
  find(field: Text, is: string): Promise<M | null>
}

export interface HookContext<Name extends keyof Secrets> extends Outer<Name> {
  db: HookDb
}

/**
 * The code of a hook, which runs as the service of its `role`. Reads and operations are in the
 * tenant of the record they name. It answers with text, with JSON, or with nothing.
 */
export type Hook<Name extends keyof Secrets> = (context: HookContext<Name>, heard: Heard) => Promise<unknown>

declare global {
  /** To Atom's log. */
  const console: { log(...of: unknown[]): void; error(...of: unknown[]): void }
}

/** What each operation takes. */
export interface Operations {
  "Company.mark_overdue": {
  }
  "LoanRequest.approve": {
    note?: string | null
  }
  "LoanRequest.refuse": {
    note: string
  }
}

/** What each operation answers with. */
export interface Results {
  "Company.mark_overdue": bigint
  "LoanRequest.approve": Id
  "LoanRequest.refuse": Id
}

/** What each function takes. */
export interface Functions {
}

/** What each function answers with. */
export interface FunctionResults {
}

/** The secrets of each function and hook. */
export interface Secrets {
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

export interface ReadDb {
  Human: Reads<Human>
  Device: Reads<Device>
  ServiceAccount: Reads<ServiceAccount>
  Workload: Reads<Workload>
  Application: Reads<Application>
  Agent: Reads<Agent>
  Company: Reads<Company>
  Item: Reads<Item>
  Loan: Reads<Loan>
  LoanRequest: Reads<LoanRequest>
  File: Reads<File>
}

export interface HookDb {
  Human: Finds<Human, "name" | "managed_by" | "alias" | "external_id">
  Device: Finds<Device, "name" | "managed_by" | "alias" | "external_id">
  ServiceAccount: Finds<ServiceAccount, "name" | "managed_by" | "alias" | "external_id">
  Workload: Finds<Workload, "name" | "managed_by" | "alias" | "external_id">
  Application: Finds<Application, "name" | "managed_by" | "alias" | "external_id">
  Agent: Finds<Agent, "name" | "managed_by" | "alias" | "external_id">
  Company: Finds<Company, "name" | "time_zone" | "alias" | "managed_by">
  Item: Finds<Item, "category" | "name" | "notes" | "serialNumber">
  Loan: Finds<Loan, never>
  LoanRequest: Finds<LoanRequest, "note" | "reason">
  File: Finds<File, "alias" | "name">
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
