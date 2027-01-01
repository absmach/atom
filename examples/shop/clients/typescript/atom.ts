// Written from the app's models: do not edit it.
// The client of this app's API, from its models: change those.
//
//   const atom = connect({ url: "http://localhost:8080", token })
//   const { items, next } = await atom.list("Model", { where: { field: "value" } })
/* eslint-disable */

/** The app's models: what a record holds, and what changes one takes. */
export interface Models {
  Human: {
    record: {
      id: Id
      name: string
      status: "active" | "inactive" | "suspended"
      managed_by: string | null
      alias: string | null
      external_id: string | null
      revision: number
      tenant: Id | null
    }
    create: never
    update: {
      name?: string
      alias?: string | null
      external_id?: string | null
    }
    holds: { sums: "revision"; times: never; json: never; kinds: never }
    refs: { tenant: "Shop" }
    sets: {}
    lists: {}
    revision: never
    actions: "manage_access" | "manage_credentials"
    shares: never
  }
  Device: {
    record: {
      id: Id
      name: string
      status: "active" | "inactive" | "suspended"
      managed_by: string | null
      alias: string | null
      external_id: string | null
      revision: number
      tenant: Id | null
    }
    create: never
    update: {
      name?: string
      alias?: string | null
      external_id?: string | null
    }
    holds: { sums: "revision"; times: never; json: never; kinds: never }
    refs: { tenant: "Shop" }
    sets: {}
    lists: {}
    revision: never
    actions: "manage_access" | "manage_credentials"
    shares: never
  }
  ServiceAccount: {
    record: {
      id: Id
      name: string
      status: "active" | "inactive" | "suspended"
      managed_by: string | null
      alias: string | null
      external_id: string | null
      revision: number
      tenant: Id | null
    }
    create: never
    update: {
      name?: string
      alias?: string | null
      external_id?: string | null
    }
    holds: { sums: "revision"; times: never; json: never; kinds: never }
    refs: { tenant: "Shop" }
    sets: {}
    lists: {}
    revision: never
    actions: "manage_access" | "manage_credentials"
    shares: never
  }
  Workload: {
    record: {
      id: Id
      name: string
      status: "active" | "inactive" | "suspended"
      managed_by: string | null
      alias: string | null
      external_id: string | null
      revision: number
      tenant: Id | null
    }
    create: never
    update: {
      name?: string
      alias?: string | null
      external_id?: string | null
    }
    holds: { sums: "revision"; times: never; json: never; kinds: never }
    refs: { tenant: "Shop" }
    sets: {}
    lists: {}
    revision: never
    actions: "manage_access" | "manage_credentials"
    shares: never
  }
  Application: {
    record: {
      id: Id
      name: string
      status: "active" | "inactive" | "suspended"
      managed_by: string | null
      alias: string | null
      external_id: string | null
      revision: number
      tenant: Id | null
    }
    create: never
    update: {
      name?: string
      alias?: string | null
      external_id?: string | null
    }
    holds: { sums: "revision"; times: never; json: never; kinds: never }
    refs: { tenant: "Shop" }
    sets: {}
    lists: {}
    revision: never
    actions: "manage_access" | "manage_credentials"
    shares: never
  }
  Agent: {
    record: {
      id: Id
      name: string
      status: "active" | "inactive" | "suspended"
      managed_by: string | null
      alias: string | null
      external_id: string | null
      revision: number
      tenant: Id | null
    }
    create: never
    update: {
      name?: string
      alias?: string | null
      external_id?: string | null
    }
    holds: { sums: "revision"; times: never; json: never; kinds: never }
    refs: { tenant: "Shop" }
    sets: {}
    lists: {}
    revision: never
    actions: "manage_access" | "manage_credentials"
    shares: never
  }
  Item: {
    record: {
      id: Id
      name: string
      price: number
      shop: Id
      stock: number
      version: number
    }
    create: {
      name: string
      price: number
      stock: number
    }
    update: {
      name?: string
      price?: Amount<number>
      stock?: Amount<number>
    }
    holds: { sums: "price" | "stock" | "version"; times: never; json: never; kinds: never }
    refs: { shop: "Shop" }
    sets: {}
    lists: {}
    revision: "version"
    actions: "reserve"
    shares: never
  }
  Reservation: {
    record: {
      id: Id
      item: Id
      note: string | null
      owner: Id
      paid: boolean
      quantity: number
      shop: Id
      total: number
    }
    create: never
    update: {
      item?: Id
      note?: string | null
      owner?: Id
      paid?: boolean
      quantity?: Amount<number>
      total?: Amount<number>
    }
    holds: { sums: "quantity" | "total"; times: never; json: never; kinds: never }
    refs: { item: "Item"; owner: "Human"; shop: "Shop" }
    sets: {}
    lists: {}
    revision: never
    actions: "release"
    shares: never
  }
  Shop: {
    record: {
      id: Id
      name: string
      time_zone: string | null
      alias: string | null
      status: "active" | "inactive" | "frozen" | "deleted"
      managed_by: string | null
    }
    create: never
    update: {
      name?: string
      time_zone?: string | null
      alias?: string | null
    }
    holds: { sums: never; times: never; json: never; kinds: never }
    refs: {}
    sets: {}
    lists: {}
    revision: never
    actions: "check_access" | "manage_access" | "manage_members" | "provision_pki"
    shares: never
  }
  File: {
    record: {
      id: Id
      alias: string | null
      name: string | null
      public: boolean
      tenant: Id | null
    }
    create: never
    update: {
      alias?: string | null
      name?: string | null
      public?: boolean
    }
    holds: { sums: never; times: never; json: never; kinds: never }
    refs: { tenant: "Shop" }
    sets: {}
    lists: {}
    revision: never
    actions: "manage_access"
    shares: never
  }
}

/** The app's own operations, for `execute`. */
export interface Operations {
  "Item.reserve": {
    input: {
      note?: string | null
      quantity: Long
    }
    result: {
      remaining: Long
      reservation: Id
      total: Long
    }
  }
  "Reservation.release": {
    input: {
    }
    result: boolean
  }
}

/** The jobs that the app leaves to a server of its own, for `work`, each with the model of its records. */
export interface Jobs {
}

/** The id of a record. */
export type Id = string
export type Model = keyof Models & string
/** A record as it is read. `null`: it has none, or the person may not read it. */
export type Read<M extends Model> = Models[M]["record"]
/** What a new record takes. */
export type Create<M extends Model> = Models[M]["create"]
/** What a change of a record takes. A field that is left out stays as it is. */
export type Update<M extends Model> = Models[M]["update"]
/**
 * A whole number that may be beyond 2^53, which a `number` would round: it is a
 * `bigint` then. `BigInt(it)` is exact, and `Number(it)` is not always.
 */
export type Long = number | bigint
/** Another number, or how much to add to the one the record holds. */
export type Amount<N extends Long> = N | { add: N }

type Refs<M extends Model> = Models[M]["refs"]
type Ref<M extends Model> = keyof Refs<M> & string
type Of<M extends Model, R> = R extends keyof Refs<M> ? (Refs<M>[R] extends Model ? Refs<M>[R] : never) : never
type Own<M extends Model> = keyof Read<M> & string
type Beyond<M extends Model, R extends Ref<M> = Ref<M>> = { [K in R]: `${K}.${Own<Of<M, K>>}` }[R]
type At<M extends Model, P> = P extends `${infer R}.${infer F}`
  ? F extends keyof Read<Of<M, R>> ? Read<Of<M, R>>[F] | null : never
  : P extends keyof Read<M> ? Read<M>[P] : never
/** A field of the model, or `customer.name` of the record a reference names. */
export type Field<M extends Model> = Own<M> | Beyond<M>
type Whole<M extends Model, J extends Ref<M>> = Read<M> & { [P in Beyond<M, J>]: At<M, P> }
type Got<M extends Model, J extends Ref<M>, F extends Field<M>, S extends SetOf<M> = never> =
  & ([F] extends [never] ? Whole<M, J> : { [P in F | "id"]: At<M, P> })
  & { [P in S]: Id[] | null }
/** A set of the model: `watchers`. */
export type SetOf<M extends Model> = keyof Models[M]["sets"] & string

type Holds<M extends Model> = Models[M]["holds"]
/** The model's fields that a query may use, by its keys. */
interface Uses<M extends Model> {
  where: Exclude<Own<M>, Holds<M>["kinds"]>
  sort: Exclude<Own<M>, Holds<M>["kinds"] | Holds<M>["json"]>
  by: Exclude<Own<M>, Holds<M>["json"]>
  sum: Holds<M>["sums"]
  min: Holds<M>["sums"] | Holds<M>["times"]
}
/** Those of the records that references name too. */
type May<M extends Model, K extends keyof Uses<Model>> =
  Uses<M>[K] | { [R in Ref<M>]: `${R}.${Uses<Of<M, R>>[K]}` }[Ref<M>]

type Test<T> = T | T[] | null | { eq?: T; ne?: T | null; lt?: T; le?: T; gt?: T; ge?: T; in?: T[] }
/** Of JSON, only whether there is any. */
type Tested<T> = unknown extends T ? null | { ne: null } : Test<NonNullable<T>>
/**
 * What the records must be, all of it: `{ status: "open", total: { ge: 100 } }`.
 * A list means one of these, and `null` that there is none. A set has the
 * record with that id.
 */
export type Where<M extends Model> =
  & { [P in May<M, "where">]?: Tested<At<M, P>> }
  & { [P in keyof Models[M]["sets"] | keyof Models[M]["lists"]]?: Test<Id> }

export interface Query<
  M extends Model, J extends Ref<M> = never, F extends Field<M> = never, S extends SetOf<M> = never,
> {
  where?: Where<M>
  /** Words to find in the fields marked `@search`. */
  search?: string
  sort?: { field: Uses<M>["sort"]; desc?: boolean }
  /** The fields to return. All of them without it. */
  fields?: F[]
  /** References whose records come along whole, as `customer.name`. */
  joins?: J[]
  /**
   * Sets whose members come with each record, by id: `null` for one the caller
   * may not read. 100 of each at most, and `members` pages through more.
   */
  sets?: S[]
  /** 50 without it, 1000 at most. */
  limit?: number
  /** The `next` of the page before. */
  after?: Next | null
}
export interface Next { id: Id; sort?: unknown }
export interface Page<T> {
  items: T[]
  /** Send it as `after` for the page that follows. `null`: this is the last. */
  next: Next | null
  total?: number
}
/** Which of the actions `A` the caller may do with each record of a page, by its id. */
export type Allowed<A extends string> = [A] extends [never] ? unknown : { allowed: Record<Id, A[]> }

type By<M extends Model> = May<M, "by">
type Sum<M extends Model> = May<M, "sum">
type Min<M extends Model> = May<M, "min">
export interface Summary<
  M extends Model, B extends By<M> = never,
  S extends Sum<M> = never, A extends Sum<M> = never, L extends Min<M> = never, H extends Min<M> = never,
> {
  where?: Where<M>
  search?: string
  /** One group for each value of these. One group of all without it. */
  by?: B[]
  sum?: S[]
  avg?: A[]
  min?: L[]
  max?: H[]
  sort?: {
    field: NoInfer<"count" | B | `sum.${S}` | `avg.${A}` | `min.${L}` | `max.${H}`>
    desc?: boolean
  }
  limit?: number
}
type Added<K extends string, P extends string, T> = [P] extends [never] ? unknown : { [Q in K]: { [F in P]: T | null } }
type Found<K extends string, M extends Model, P extends string> = [P] extends [never] ? unknown : { [Q in K]: { [F in P]: At<M, F> | null } }
/** A sum is null where there is nothing that the caller may read. */
export type Group<
  M extends Model, B extends By<M> = never,
  S extends Sum<M> = never, A extends Sum<M> = never, L extends Min<M> = never, H extends Min<M> = never,
> =
  & { by: { [P in B]: At<M, P> }; count: number }
  & Added<"sum", S, Long> & Added<"avg", A, number> & Found<"min", M, L> & Found<"max", M, H>

export interface Once {
  /**
   * Your own name for this write. Atom makes it once however often it is sent
   * under it, for a day. Without it, each call has a new one.
   */
  retryKey?: string
}
/** A model that counts its changes takes the revision you read, so that nobody's change is lost. */
export type Changing<M extends Model> =
  [Models[M]["revision"]] extends [never] ? [options?: Once] : [options: Once & { revision: number }]
export interface Made {
  id: Id
  /** What the record is at now, for a model that counts. */
  revision?: number
}

/** The record that an earlier write of the same group makes, by its place. */
export interface Created { created: number }
type Linked<M extends Model, V> = {
  [K in keyof V]: K extends keyof Refs<M> ? V[K] | Created : V[K]
}
type Counted<M extends Model> = [Models[M]["revision"]] extends [never] ? object : { revision: number | undefined }
export type Write = {
  [M in Model]:
    | ([Create<M>] extends [never] ? never : { op: "create"; model: M; values: Linked<M, Create<M>> })
    | ({ op: "update"; model: M; id: Id | Created; values: Linked<M, Update<M>> } & Counted<M>)
    | ({ op: "delete"; model: M; id: Id | Created } & Counted<M>)
    | ([keyof Models[M]["sets"]] extends [never] ? never : {
        op: "members"; model: M; id: Id | Created; field: keyof Models[M]["sets"]; member: Id | Created; remove?: boolean
      } & Counted<M>)
}[Model]

/** Something one may do with a record: `update.price` is changing that field, or what is in that set. */
export type Action<M extends Model> =
  | "read" | "update" | "delete" | "manage_access" | Models[M]["actions"]
  | `read.${Exclude<Own<M>, "id" | Holds<M>["kinds"]> | SetOf<M>}` | `update.${(keyof Update<M> & string) | SetOf<M>}`
export interface Asking {
  /** Another than the caller. The caller needs `check_access`. */
  subject?: Id
  /** The request attributes that the app's rules read. */
  context?: Record<string, string>
}
export interface Access {
  /** Whether they may read it. */
  found: boolean
  actions: { action: string; allowed: boolean }[]
  fields: { name: string; read: boolean; update: boolean }[]
}

type Named<O extends keyof Operations> = Operations[O]["input"]
type Input<O extends keyof Operations> =
  Partial<Named<O>> extends Named<O> ? [input?: Named<O>, options?: Once] : [input: Named<O>, options?: Once]

/** A job that the app leaves to a server of its own, and that this one has. */
export interface Job<J extends keyof Jobs = keyof Jobs> {
  name: J
  /** The record it is for. */
  id: Id
  tenant: Id | null
  /**
   * The same each time this job is tried, and another once it is started anew:
   * a name for what must happen once, such as the `retryKey` of a write.
   */
  run: string
  /** 1 for the first. */
  attempt: number
  startedBy: Id | null
  /**
   * For what the job does: in its tenant, and as part of it. Atom refuses a
   * write once the job is another server's.
   */
  atom: Atom
  /** Aborted once the job is not this server's any more: stop then. */
  signal: AbortSignal
}
export interface Working {
  /** How many jobs to do at the same time: 1 without it. */
  atOnce?: number
  /** Take no more once it is aborted. Those under way are finished. */
  signal?: AbortSignal
  /** Told what went wrong, with the job if it was in one. Without it, the console is. */
  onError?: (error: unknown, job?: Job) => void
}
interface Taken {
  job: keyof Jobs; id: Id; tenant_id: Id | null; run: string; attempt: number; started_by: Id | null; claim: string
}
/** What a job throws that is of no use to try again: a person looks at it then. */
export class GiveUp extends Error {}

export interface Share { id: Id; grant: string | null; principal_id: Id | null; group_type: string | null; group_id: Id | null; expires_at: number | null }
export interface Session { entityId: Id; tenantId: Id | null; expiresAt: string }

/** Atom said no, or nothing. */
export class AtomError extends Error {
  /** The HTTP status. 0 when Atom did not answer: that is not a no. */
  readonly status: number
  readonly code: string
  /** Someone changed the record since you read it, and it is at this revision now. Read it again. */
  readonly revision: number | undefined
  /** When to ask again, in seconds. */
  readonly retryAfter: number | undefined

  constructor(status: number, code: string, message: string, more: { revision?: number; retryAfter?: number; cause?: unknown } = {}) {
    super(message, { cause: more.cause })
    this.name = "AtomError"
    this.status = status
    this.code = code
    this.revision = more.revision
    this.retryAfter = more.retryAfter
  }

  /** Whether the same request may succeed a moment later. */
  get passing(): boolean {
    return [0, 429, 502, 503, 504].includes(this.status)
  }
}

export interface Options {
  /** Where Atom answers: `http://localhost:8080`, or `/atom` for a page behind the same address. */
  url: string
  /**
   * Whose rules decide: a person's token, or a service's own. Without one, the
   * browser's session cookie does, and is renewed when it runs out.
   */
  token?: string | (() => string | Promise<string>)
  /** The tenant to work in. Needed by callers who belong to several. */
  tenant?: Id
  /** How long to wait for an answer, in milliseconds: 30 000 without it. */
  timeout?: number
  /** How often to send again what got no answer: twice without it. */
  retries?: number
  fetch?: (url: string, init: RequestInit) => Promise<Response>
}

/** The app's API, for one caller. */
export function connect(options: Options): Atom {
  return new Atom(options)
}

export class Atom {
  readonly #to: Options
  /** What ends its calls, and the claim of the job that they are for. */
  readonly #part: { signal?: AbortSignal | undefined; claim?: string }

  constructor(options: Options, part: { signal?: AbortSignal | undefined; claim?: string } = {}) {
    this.#to = options
    this.#part = part
  }

  /** The same for a caller with another token. */
  as(token: NonNullable<Options["token"]>): Atom {
    // A job is this caller's.
    return new Atom({ ...this.#to, token }, { signal: this.#part.signal })
  }

  /** The same in another tenant. */
  in(tenant: Id): Atom {
    return new Atom({ ...this.#to, tenant }, this.#part)
  }

  /**
   * The records the caller may read, a page at a time. With `actions`, the page
   * says for the buttons of each row what they may do with it: `allowed[id]`.
   */
  list<
    M extends Model, const F extends Field<M> = never, const J extends Ref<M> = never,
    const S extends SetOf<M> = never, const A extends Action<M> = never,
  >(
    model: M, query: Query<M, J, F, S> & { total?: boolean; actions?: A[] } = {},
  ): Promise<Page<Got<M, J, F, S>> & Allowed<A>> {
    return this.#post("/app/list", { model, ...asked(query) })
  }

  /** All of them, one after another: `for await (const item of atom.all("Item"))`. */
  async *all<
    M extends Model, const F extends Field<M> = never, const J extends Ref<M> = never,
    const S extends SetOf<M> = never,
  >(
    model: M, query: Query<M, J, F, S> = {},
  ): AsyncGenerator<Got<M, J, F, S>, void, undefined> {
    let after = query.after ?? null
    do {
      const page: Page<Got<M, J, F, S>> = await this.list(model, { ...query, after })
      yield* page.items
      after = page.next
    } while (after)
  }

  /** One record. `null`: it is not there, or not the caller's to read. */
  async get<
    M extends Model, const F extends Field<M> = never, const J extends Ref<M> = never,
    const S extends SetOf<M> = never,
  >(
    model: M, id: Id, query: { fields?: F[]; joins?: J[]; sets?: S[] } = {},
  ): Promise<Got<M, J, F, S> | null> {
    try {
      return await this.#post("/app/get", { model, id, ...query })
    } catch (e) {
      if (e instanceof AtomError && e.status === 404) return null
      throw e
    }
  }

  /** The records the caller may read, counted and added up. */
  async summary<
    M extends Model, const B extends By<M> = never,
    const S extends Sum<M> = never, const A extends Sum<M> = never,
    const L extends Min<M> = never, const H extends Min<M> = never,
  >(model: M, query: Summary<M, B, S, A, L, H> = {}): Promise<Group<M, B, S, A, L, H>[]> {
    const { items } = await this.#post<{ items: Group<M, B, S, A, L, H>[] }>("/app/summary", { model, ...asked(query) })
    return items
  }

  create<M extends Model>(model: M, values: Create<M>, options?: Once): Promise<Made> {
    return this.#write("/app/create", { model, values }, options)
  }

  update<M extends Model>(model: M, id: Id, values: Update<M>, ...[options]: Changing<M>): Promise<Made> {
    return this.#write("/app/update", { model, id, values }, options)
  }

  async delete<M extends Model>(model: M, id: Id, ...[options]: Changing<M>): Promise<void> {
    await this.#write("/app/delete", { model, id }, options)
  }

  /** Several writes, in order: all of them, or none. */
  async write(writes: Write[], options?: Once): Promise<Made[]> {
    const { items } = await this.#write<{ items: Made[] }>("/app/write", { writes: writes.map(counted) }, options)
    return items
  }

  /** Run one of the app's own operations on a record. It answers with the operation's result. */
  async execute<O extends keyof Operations>(
    operation: O, id: Id, ...[input, options]: Input<O>
  ): Promise<Operations[O]["result"]> {
    type Done = { result: Operations[O]["result"] }
    const { result } = await this.#write<Done>("/app/execute", { operation, id, input: input ?? {} }, options)
    return result
  }

  /** Add to a set of a record. */
  add<M extends Model>(model: M, id: Id, field: SetOf<M>, member: Id, ...[options]: Changing<M>): Promise<Made> {
    return this.#write("/app/members", { model, id, field, member }, options)
  }

  /** Take out of a set of a record. */
  remove<M extends Model>(model: M, id: Id, field: SetOf<M>, member: Id, ...[options]: Changing<M>): Promise<Made> {
    return this.#write("/app/members", { model, id, field, member, remove: true }, options)
  }

  /** Who is in a set of a record, by id. */
  members<M extends Model>(
    model: M, id: Id, field: SetOf<M>, page: { after?: Id | null; limit?: number } = {},
  ): Promise<{ items: { id: Id }[]; next: Id | null }> {
    return this.#get("/app/members", { model, id, field, ...page })
  }

  /** Whether one may do an action on a record. */
  async check<M extends Model>(model: M, id: Id, action: Action<M>, asking: Asking = {}): Promise<boolean> {
    const { subject, context } = asking
    const body = { model, id, action, context, subject_id: subject }
    const { allowed } = await this.#post<{ allowed: boolean }>(subject ? "/authz/check" : "/app/check", body)
    return allowed
  }

  /** All that one may do with a record, in one answer: for the buttons of a page. */
  access<M extends Model>(model: M, id: Id, asking: { subject?: Id } = {}): Promise<Access> {
    return this.#post("/app/access", { model, id, subject_id: asking.subject })
  }

  /** Who a record is shared with. */
  async shares<M extends Model>(model: M, id: Id): Promise<Share[]> {
    const { items } = await this.#get<{ items: Share[] }>("/app/grants", { resource_type: model, resource_id: id })
    return items
  }

  /** Share a record with a caller or a group, until a time in seconds since 1970. */
  async share<M extends Model>(
    model: M, id: Id, as: Models[M]["shares"],
    to: { principal: { type: string; id: Id } } | { group: { type: string; id: Id } },
    until?: number,
  ): Promise<Id> {
    const body = { template: as, resource: { type: model, id }, ...to, expires_at: until }
    return (await this.#post<Made>("/app/grants", body, false)).id
  }

  /** Take one of the `shares` back. */
  async unshare(share: Id): Promise<void> {
    const tenant = this.#to.tenant
    await this.call("DELETE", `/app/grants/${share}${tenant ? `?tenant_id=${tenant}` : ""}`)
  }

  /**
   * Do the jobs that the app leaves to a server of its own, as they come, until
   * `signal` is aborted:
   *
   *   await atom.work({ render_report: async (job) => { ... } }, { signal })
   *
   * A job is done once its function returns, and tried again after a pause when
   * it throws. It may run again after it did its work, if nobody could say so:
   * what it does twice must count once. Throws when the caller may not take one.
   */
  async work(jobs: { [J in keyof Jobs]?: (job: Job<J>) => Promise<unknown> }, options: Working = {}): Promise<void> {
    const { atOnce = 1, signal, onError = (e, job) => console.error(job ? `${job.name} on ${job.id}:` : "no jobs from Atom:", e) } = options
    const waiting = new Atom({ ...this.#to, timeout: 30_000 }, { signal })
    const body = { jobs: Object.keys(jobs), wait: 20, tenant_id: this.#to.tenant }
    const running = new Set<Promise<unknown>>()
    let silent = 0
    try {
      while (!signal?.aborted) {
        if (running.size >= atOnce) {
          await Promise.race(running)
          continue
        }
        try {
          const { job } = await waiting.call<{ job: Taken | null }>("POST", "/app/jobs/take", body)
          silent = 0
          if (!job) continue
          const run = jobs[job.job] as (job: Job) => Promise<unknown>
          const one = this.#do(job, run, onError).finally(() => running.delete(one))
          running.add(one)
        } catch (e) {
          if (signal?.aborted) break
          if (!(e instanceof AtomError && e.passing)) throw e
          onError(e)
          await pause(e.retryAfter ?? Math.min(30, 2 ** silent++), signal)
        }
      }
    } finally {
      await Promise.all(running)
    }
  }

  async #do(taken: Taken, run: (job: Job) => Promise<unknown>, onError: NonNullable<Working["onError"]>): Promise<void> {
    const { id, tenant_id: tenant, claim } = taken
    const lost = new AbortController()
    const { tenant: _, ...to } = this.#to
    const atom = new Atom(tenant ? { ...to, tenant } : to, { claim, signal: lost.signal })
    const job = {
      name: taken.job, id, tenant, run: taken.run, attempt: taken.attempt, startedBy: taken.started_by,
      atom, signal: lost.signal,
    }
    const say = (what: string, more = {}) => this.call("POST", `/app/jobs/${what}`, { claim, ...more }, true)
    // It is this server's for a minute and a half at a time.
    let missed = 0
    const keeps = setInterval(() => {
      say("keep").then(
        () => { missed = 0 },
        (e) => { if (!(e instanceof AtomError && e.passing) || ++missed > 2) lost.abort(e) },
      )
    }, 30_000)
    let end: () => Promise<unknown> = () => say("done")
    try {
      await run(job)
    } catch (e) {
      onError(e, job)
      end = () => say("fail", { error: e instanceof Error ? e.message : String(e), again: !(e instanceof GiveUp) })
    } finally {
      clearInterval(keeps)
    }
    await end().catch((e) => {
      // Another has it, or the answer to the same call before got lost.
      if (!(e instanceof AtomError && e.status === 409)) onError(e, job)
    })
  }

  /** The tenants the caller may see. */
  async tenants(): Promise<{ id: Id; name: string; alias: string | null }[]> {
    const all: { id: Id; name: string; alias: string | null }[] = []
    for (;;) {
      // The oldest first: one made meanwhile comes last.
      const path = `/tenants?order=created_at&dir=asc&limit=100&offset=${all.length}`
      const page = await this.call<{ items: typeof all; total: number }>("GET", path)
      all.push(...page.items)
      if (page.items.length === 0 || all.length >= page.total) return all
    }
  }

  /** The caller's roles in a tenant. */
  async roles(tenant: Id): Promise<string[]> {
    return (await this.call<{ roles: string[] }>("GET", `/tenants/${tenant}/my-roles`)).roles
  }

  /** Sign a person in. A browser keeps the session in a cookie; a server passes `token` on to `as`. */
  signIn(identifier: string, secret: string): Promise<{ token: string; entity_id: Id; expires_at: string }> {
    return this.call("POST", "/auth/login", { identifier, secret })
  }

  async signOut(): Promise<void> {
    await this.call("POST", "/auth/logout")
  }

  /** Who is signed in. `null`: nobody. */
  async session(): Promise<Session | null> {
    try {
      return (await this.call<{ session?: Session | null }>("GET", "/auth/session")).session ?? null
    } catch (e) {
      if (e instanceof AtomError && e.status === 401) return null
      throw e
    }
  }

  #get<T>(path: string, query: Record<string, unknown>): Promise<T> {
    const all = Object.entries({ tenant_id: this.#to.tenant, ...query })
    const given = all.filter(([, v]) => v !== undefined && v !== null).map(([k, v]) => [k, String(v)])
    return this.call("GET", `${path}?${new URLSearchParams(given)}`)
  }

  #post<T>(path: string, body: object, again = true): Promise<T> {
    return this.call("POST", path, { tenant_id: this.#to.tenant, ...body }, again)
  }

  /** Under a key of its own, a write is made once however often it is sent. */
  #write<T>(path: string, body: object, options: Once & { revision?: number } = {}): Promise<T> {
    return this.#post(path, { ...body, expected_revision: options.revision, retry_key: options.retryKey ?? key() })
  }

  /**
   * Any other call of Atom's API. `again` says that it may be sent twice: where
   * no answer comes, nobody knows whether Atom did it.
   */
  async call<T = unknown>(method: string, path: string, body?: unknown, again = method === "GET"): Promise<T> {
    let renewed = false
    for (let tries = 0; ; tries++) {
      try {
        return (await this.#send(method, path, body)) as T
      } catch (e) {
        if (!(e instanceof AtomError) || this.#part.signal?.aborted) throw e
        if (e.status === 401 && !this.#to.token && !renewed && path !== "/auth/login") {
          renewed = true
          await this.#renew(e)
          continue
        }
        // Not longer than a person waits.
        const wait = e.retryAfter ?? 0.2 * 2 ** tries * (1 + Math.random())
        if (!again || !e.passing || tries >= (this.#to.retries ?? 2) || wait > 5) throw e
        await pause(wait, this.#part.signal)
      }
    }
  }

  async #send(method: string, path: string, body: unknown): Promise<unknown> {
    const { url, token, timeout = 30_000 } = this.#to
    const headers: Record<string, string> = {}
    if (body !== undefined) headers["content-type"] = "application/json"
    const bearer = typeof token === "function" ? await token() : token
    if (bearer) headers["authorization"] = `Bearer ${bearer}`
    const { claim, signal: ends } = this.#part
    if (claim) headers["atom-job"] = claim
    const at = url.replace(/\/$/, "")
    // Whose cookie it is, unless a token says who calls, or this changes it.
    // Not on a server, which may pass on the cookies of many.
    const page = (globalThis as { location?: { reload?: () => void } }).location
    const changes = /^\/auth\/log(in|out)$/.test(path)
    const byCookie = !bearer && !changes && typeof page?.reload === "function"
    if (!bearer && changes) openedFor.delete(at)
    const mine = byCookie && openedFor.get(at)
    if (mine) headers["atom-caller"] = mine
    const late = AbortSignal.timeout(timeout)
    const init: RequestInit = { method, headers, signal: ends ? AbortSignal.any([late, ends]) : late }
    if (body !== undefined) init.body = written(body)
    let answer: Response
    let text: string
    try {
      answer = await (this.#to.fetch ?? fetch)(at + path, init)
      text = await answer.text()
    } catch (cause) {
      throw new AtomError(0, "NO_ANSWER", "Atom did not answer", { cause })
    }
    const now = byCookie && answer.headers.get("atom-caller")
    if (now) {
      const was = openedFor.get(at) ?? now
      openedFor.set(at, was)
      if (was !== now) {
        // What the page shows is not theirs, and what it does would be.
        page?.reload?.()
        throw new AtomError(409, "CALLER_CHANGED", "someone else is signed in to this browser now")
      }
    }
    const said = parsed(text)
    if (answer.ok) return said
    const { error, code, revision } = (said ?? {}) as { error?: string; code?: string; revision?: number }
    const retryAfter = Number(answer.headers.get("retry-after") ?? Number.NaN)
    throw new AtomError(answer.status, code ?? "HTTP", error ?? `Atom answered ${answer.status}`, {
      ...(typeof revision === "number" && { revision }),
      ...(Number.isFinite(retryAfter) && { retryAfter }),
    })
  }

  /**
   * A session is renewed with something that works once: two at the same time
   * would end it. So the calls of a page wait for one, and tabs take turns.
   */
  async #renew(over: AtomError): Promise<void> {
    const ask = () => this.#send("POST", "/auth/refresh", undefined)
    const page = globalThis as unknown as { navigator?: { locks?: Locks } }
    const locks = page.navigator?.locks
    renewing ??= (locks ? locks.request("atom-refresh", ask) : ask()).finally(() => {
      renewing = undefined
    })
    try {
      await renewing
    } catch (e) {
      throw e instanceof AtomError && e.passing ? e : over
    }
  }
}

/** Whom this page was opened for, by where Atom answers: a browser has one cookie for all of its pages. */
const openedFor = new Map<string, Id>()

interface Locks { request(name: string, run: () => Promise<unknown>): Promise<unknown> }
let renewing: Promise<unknown> | undefined

/** Marks a large number in JSON: nobody else's text is the same. */
const LARGE = `atom:${Math.random()}`

/** JSON, with the whole numbers that a `number` would round as bigints. */
function parsed(text: string): unknown {
  try {
    if (!/\d{16}/.test(text)) return JSON.parse(text)
    const all = /"(?:[^"\\]|\\.)*"|-?\d+(?:\.\d+)?(?:[eE][+-]?\d+)?/g
    const marked = text.replace(all, (one) =>
      /^-?\d+$/.test(one) && !Number.isSafeInteger(Number(one)) ? `{"${LARGE}":"${one}"}` : one,
    )
    return JSON.parse(marked, (_, value) => {
      const large: unknown = value?.[LARGE]
      return typeof large === "string" && /^-?\d+$/.test(large) ? BigInt(large) : value
    })
  } catch {
    return undefined
  }
}

function written(body: unknown): string {
  let large = false
  const text = JSON.stringify(body, (_, value) => {
    if (typeof value !== "bigint") return value
    large = true
    return `${LARGE} ${value}`
  })
  return large ? text.replace(new RegExp(`"${LARGE} (-?\\d+)"`, "g"), "$1") : text
}

/** Wait some seconds, or until `signal` is aborted. */
function pause(seconds: number, signal?: AbortSignal): Promise<void> {
  return new Promise((go) => {
    if (signal?.aborted) return go()
    const over = () => {
      clearTimeout(timer)
      signal?.removeEventListener("abort", over)
      go()
    }
    const timer = setTimeout(over, seconds * 1000)
    signal?.addEventListener("abort", over)
  })
}

function key(): string {
  const bytes = crypto.getRandomValues(new Uint8Array(16))
  return Array.from(bytes, (b) => b.toString(16).padStart(2, "0")).join("")
}

function counted({ revision, ...write }: Write & { revision?: number | undefined }): object {
  return { ...write, expected_revision: revision }
}

/** A query as Atom takes it. */
function asked({ where, ...rest }: { where?: object }): object {
  const filters = Object.entries(where ?? {}).flatMap(([field, test]): object[] => {
    if (test === undefined) return []
    if (test === null) return [{ field, op: "is_null" }]
    if (Array.isArray(test)) return [{ field, op: "in", values: test }]
    if (typeof test !== "object") return [{ field, op: "eq", value: test }]
    return Object.entries(test).filter(([, v]) => v !== undefined).map(([op, value]) => {
      if (op === "in") return { field, op, values: value }
      return op === "ne" && value === null ? { field, op: "not_null" } : { field, op, value }
    })
  })
  return { ...rest, filters }
}
