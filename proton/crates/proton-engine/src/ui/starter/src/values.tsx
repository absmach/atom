// How a field's value is shown, and how it is filled in.
import { useMemo } from "react"
import { Link } from "./address"
import { list, mine, nameOf, type Row, useAsk, useMe } from "./api"
import { Badge, INPUT } from "./kit"
import { type Field, model, plan, words } from "./plan"

const HOUR = 3600
const two = (n: number) => String(n).padStart(2, "0")

const day = (seconds: number) =>
  new Date(seconds * 1000).toLocaleDateString(undefined, { dateStyle: "medium", timeZone: "UTC" })
const moment = (seconds: number) =>
  new Date(seconds * 1000).toLocaleString(undefined, { dateStyle: "medium", timeStyle: "short" })
const money = (cents: number) =>
  (cents / 100).toLocaleString(undefined, { minimumFractionDigits: 2, maximumFractionDigits: 2 })
const long = (seconds: number) =>
  seconds % HOUR === 0 ? `${seconds / HOUR} h` : `${Math.round(seconds / 60)} min`

/** The field `name` of `row`, a record of the model `of`. */
export function Value({ of, row, name }: { of: string; row: Row; name: string }) {
  const me = useMe()
  const field = model(of).fields[name]
  const value = row[name]
  if (value === null || value === undefined || value === "") return <span className="text-quiet">–</span>
  switch (field?.type) {
    case "yes_no":
      return value ? "Yes" : "No"
    case "one_of":
      return <Badge>{words(String(value))}</Badge>
    case "money":
      return money(Number(value))
    case "time":
      return moment(Number(value))
    case "date":
      return day(Number(value))
    case "duration":
      return long(Number(value))
    case "json":
      return <pre className="overflow-x-auto text-xs">{JSON.stringify(value, null, 2)}</pre>
    case "person":
      return value === me.id ? "You" : "Someone"
    case "record": {
      const label = model(field.model ?? "").label
      const text = (label && row[`${name}.${label}`]) ?? (value === me.id ? "You" : `A ${model(field.model ?? "").name}`)
      const page = plan.screens.find((s) => s.kind === "detail" && s.model === field.model && mine(me, s.roles))
      return page ? (
        <Link to={`/${page.id}/${value}`} className="text-primary hover:underline">
          {String(text)}
        </Link>
      ) : (
        String(text)
      )
    }
    default:
      return <span className="wrap-anywhere">{String(value)}</span>
  }
}

/** What a form holds for a field: text, as the inputs have it. */
export type Draft = Record<string, string>

/** `value` as an input has it. */
export function drafted(field: Field, value: unknown): string {
  if (value === null || value === undefined) return ""
  const n = Number(value)
  switch (field.type) {
    case "money":
      return (n / 100).toFixed(2)
    case "date":
      return new Date(n * 1000).toISOString().slice(0, 10)
    case "time": {
      const d = new Date(n * 1000)
      const date = `${d.getFullYear()}-${two(d.getMonth() + 1)}-${two(d.getDate())}`
      return `${date}T${two(d.getHours())}:${two(d.getMinutes())}`
    }
    case "duration":
      return String(n / 60)
    case "json":
      return JSON.stringify(value, null, 2)
    default:
      return String(value)
  }
}

/** What an input has, as Atom takes it. */
export function parsed(field: Field, text: string): unknown {
  if (field.type === "yes_no") return text === "true"
  if (text === "") return null
  switch (field.type) {
    case "number":
      return Number.isSafeInteger(Number(text)) ? Number(text) : BigInt(text)
    case "money":
      return Math.round(Number(text) * 100)
    case "date":
      return Date.parse(`${text}T00:00Z`) / 1000
    case "time":
      return new Date(text).getTime() / 1000
    case "duration":
      return Math.round(Number(text) * 60)
    case "json":
      return JSON.parse(text)
    case "person":
      return `human:${text}`
    default:
      return text
  }
}

const TYPES: Partial<Record<Field["type"], string>> = {
  number: "number",
  money: "number",
  duration: "number",
  date: "date",
  time: "datetime-local",
}
const LONG = /description|note|text|body|content|comment|message/i

/** The input for a field, with its label. */
export function Input({ name, field, value, onChange }: {
  name: string
  field: Field
  value: string
  onChange: (value: string) => void
}) {
  const all = { required: field.required, value, className: INPUT, "data-field": name }
  const label = words(name) + (field.type === "duration" ? " (minutes)" : "")
  if (field.type === "yes_no") {
    return (
      <label className="flex items-center gap-2 text-sm">
        <input
          type="checkbox"
          data-field={name}
          className="size-4 accent-primary"
          checked={value === "true"}
          onChange={(e) => onChange(String(e.target.checked))}
        />
        {label}
      </label>
    )
  }
  const input = () => {
    if (field.type === "one_of") {
      const options = (field.values ?? []).map((v) => ({ id: v, name: words(v) }))
      return <Choice {...all} options={options} onPick={onChange} />
    }
    if (field.type === "record" || field.type === "person") {
      return <Records {...all} model={field.model ?? "Human"} onPick={onChange} />
    }
    if (field.type === "json" || (field.type === "text" && LONG.test(name))) {
      return <textarea {...all} rows={4} onChange={(e) => onChange(e.target.value)} />
    }
    const step = field.type === "money" ? "0.01" : undefined
    return <input {...all} type={TYPES[field.type] ?? "text"} step={step} onChange={(e) => onChange(e.target.value)} />
  }
  return (
    <label className="block space-y-1.5 text-sm font-medium">
      <span>
        {label}
        {field.required ? null : <span className="font-normal text-quiet"> (optional)</span>}
      </span>
      {input()}
    </label>
  )
}

interface Picks {
  required?: boolean
  value: string
  className?: string
  "data-field"?: string
  "aria-label"?: string
  onPick: (id: string) => void
}

function Choice({ options, onPick, ...rest }: Picks & { options: { id: string; name: string }[] }) {
  return (
    <select {...rest} onChange={(e) => onPick(e.target.value)}>
      <option value="">{rest.required ? "Choose…" : "None"}</option>
      {options.map((o) => (
        <option key={o.id} value={o.id}>
          {o.name}
        </option>
      ))}
    </select>
  )
}

/** A choice of a model's records, by name. */
export function Records({ model: of, ...rest }: Picks & { model: string }) {
  const me = useMe()
  const label = model(of).label
  const sort = label ? { field: label, desc: false } : undefined
  const { value } = useAsk(() => list(me, of, [], { sort, limit: 500 }), [me, of])
  const options = useMemo(() => (value?.items ?? []).map((r) => ({ id: r.id, name: nameOf(of, r) })), [value, of])
  return <Choice {...rest} options={options} />
}
