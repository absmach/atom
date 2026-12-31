// Who is signed in, and what they ask Atom.
import { createContext, useContext, useEffect, useReducer, useState } from "react"
import { type Access, type Atom, AtomError, connect, type Id } from "./atom"
import { model } from "./plan"

export interface Me {
  id: Id
  roles: string[]
  /** Everything the app's API does, with the types of its models. */
  atom: Atom
  tenant: { id: Id; name: string } | null
  tenants: { id: Id; name: string }[]
}

export const MeContext = createContext<Me | null>(null)

export function useMe(): Me {
  const me = useContext(MeContext)
  if (!me) throw new Error("nobody is signed in here")
  return me
}

/** Atom as the browser's session. */
export const nobody = connect({ url: "/atom" })

const SIGNED_OUT = "signed-out"

export function onSignedOut(told: () => void): () => void {
  addEventListener(SIGNED_OUT, told)
  return () => removeEventListener(SIGNED_OUT, told)
}

/** What went wrong, for the person. */
export function said(e: unknown): string {
  if (!(e instanceof AtomError)) return e instanceof Error ? e.message : String(e)
  if (e.status === 401) dispatchEvent(new Event(SIGNED_OUT))
  if (e.revision !== undefined) return "Someone else changed this meanwhile. Load the page again to see it as it is now."
  if (e.status === 0) return "No answer. Check the connection and try again."
  if (e.status === 403) return "You may not do this."
  return e.message
}

/** What `ask` answers: asked again when `on` changes, and by `again`. */
export function useAsk<T>(ask: () => Promise<T>, on: unknown[]): { value?: T; error?: string; again: () => void } {
  const [answer, setAnswer] = useState<{ value?: T; error?: string }>({})
  const [turn, again] = useReducer((n: number) => n + 1, 0)
  useEffect(() => {
    let wanted = true
    ask().then(
      (value) => wanted && setAnswer({ value }),
      (e) => wanted && setAnswer({ error: said(e) }),
    )
    return () => {
      wanted = false
    }
  }, [...on, turn])
  return { ...answer, again }
}

// The general screens know their models only by name, from the plan. A screen
// made for this app uses `me.atom` itself, which knows the types.

export type Row = { id: Id } & Record<string, unknown>
interface Query {
  where?: Record<string, unknown>
  search?: string
  sort?: { field: string; desc: boolean }
  limit?: number
  /** Ask which of these I may do with each record: `allowed` of the answer has them by id. */
  actions?: string[]
}
interface ByName {
  list(model: string, query: object): Promise<{ items: Row[]; next: unknown; allowed?: Record<Id, string[]> }>
  get(model: string, id: Id, query: object): Promise<Row | null>
  create(model: string, values: object): Promise<{ id: Id }>
  update(model: string, id: Id, values: object, options: object): Promise<unknown>
  delete(model: string, id: Id, options: object): Promise<void>
  execute(operation: string, id: Id, input: object): Promise<Id>
  members(model: string, id: Id, field: string, page: object): Promise<{ items: { id: Id }[] }>
  add(model: string, id: Id, field: string, member: Id, options: object): Promise<unknown>
  remove(model: string, id: Id, field: string, member: Id, options: object): Promise<unknown>
  access(model: string, id: Id): Promise<Access>
  share(model: string, id: Id, as: string, to: object): Promise<Id>
}
export const byName = (me: Me): ByName => me.atom as unknown as ByName

/** `fields` of a model, with what names each record that they refer to. */
function wanted(name: string, fields: string[]): string[] {
  const of = model(name)
  const names = fields.flatMap((f) => {
    const target = of.fields[f]?.model
    const label = target && model(target).label
    return label ? [`${f}.${label}`] : []
  })
  return [...new Set([of.label, of.revision, ...fields, ...names].filter((f) => f !== null))]
}

export const list = (me: Me, name: string, fields: string[], query: Query = {}) =>
  byName(me).list(name, { ...query, fields: wanted(name, fields) })

export const get = (me: Me, name: string, id: Id, fields: string[]) =>
  byName(me).get(name, id, { fields: wanted(name, fields) })

/** The revision a change of `row` has to give, for a model that counts. */
export function at(name: string, row: Row): { revision?: number } {
  const field = model(name).revision
  return field ? { revision: Number(row[field]) } : {}
}

/** What `row` is called. */
export function nameOf(name: string, row: Row): string {
  const label = model(name).label
  return (label && row[label] ? String(row[label]) : "") || `A ${model(name).name}`
}

export const mine = (me: Me, roles: string[] | undefined): boolean =>
  roles?.some((r) => me.roles.includes(r)) ?? false

export const allows = (access: Access | undefined, action: string): boolean =>
  access?.actions.some((a) => a.action === action && a.allowed) ?? false
