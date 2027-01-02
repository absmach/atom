// The planned screens and the models they show, as `ui prepare` wrote them.
import json from "./plan.json"

export type Kind = "list" | "detail" | "create" | "edit"
export interface Screen {
  id: string
  title: string
  kind: Kind
  model: string
  roles: string[]
  fields: string[]
  /** Fields that only some of the roles see or change. */
  only: Record<string, string[]>
  /** What it offers, and to whom. */
  actions: Record<string, string[]>
  /** What a form sets without asking: `caller`, `now` or a value. */
  preset: Record<string, string>
  /** Models listed on this record's page. */
  parts: string[]
}
export interface Field {
  type: "text" | "number" | "money" | "yes_no" | "time" | "date" | "duration" | "json" | "one_of" | "record" | "person"
  required: boolean
  values?: string[]
  /** Of a `record`: its model. */
  model?: string
}
export interface Model {
  /** `order line` */
  name: string
  /** The field that names a record. */
  label: string | null
  /** The field that counts the writes, which a change has to give. */
  revision: string | null
  fields: Record<string, Field>
  /** The sets of a record: whose records are in it, and the model that keeps them. */
  sets: Record<string, { model: string; through: string }>
  shares: string[]
  /** The forms of records that are kept on another one's page. */
  forms: Screen[]
  /** A `result` that is one record names its `model`. */
  operations: Record<string, { result: { model?: unknown }; input: Record<string, Field> }>
}
interface Plan {
  /** The model whose data is kept apart. */
  tenant: string | null
  /** Whether `member` is everyone, with a role or without. */
  everyone: boolean
  screens: Screen[]
  models: Record<string, Model>
}

export const plan = json as unknown as Plan

export function model(name: string): Model {
  const found = plan.models[name]
  if (!found) throw new Error(`plan.json has no model ${name}`)
  return found
}

/** `order_line` and `startsAt` as people write them. */
export function words(name: string): string {
  const text = name.replaceAll("_", " ").replace(/([a-z])([A-Z])/g, "$1 $2").toLowerCase()
  return text.charAt(0).toUpperCase() + text.slice(1)
}
