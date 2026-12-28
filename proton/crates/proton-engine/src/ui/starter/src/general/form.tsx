import { type ReactNode, useMemo, useState } from "react"
import { at, byName, get, mine, useAsk, useMe } from "../api"
import { Form, Waiting, Wrong } from "../kit"
import { type Field, model, type Screen, words } from "../plan"
import { type Draft, drafted, Input, parsed } from "../values"

const seconds = () => Math.floor(Date.now() / 1000)

/** Makes a record as `form` says, or changes the one with `id`. */
export function RecordForm({ form, id, given = {}, done, cancel }: {
  form: Screen
  id?: string
  /** Values known already, as text: the record this one is made for. */
  given?: Record<string, string>
  done: (id: string) => void
  cancel?: () => void
}) {
  const me = useMe()
  const of = model(form.model)
  const { value: was, error } = useAsk(async () => {
    if (!id) return { row: null, may: null }
    const [row, access] = await Promise.all([
      get(me, form.model, id, form.fields),
      byName(me).access(form.model, id),
    ])
    if (!row) throw new Error("It is not there, or not yours to change.")
    return { row, may: new Set(access.fields.filter((f) => f.update).map((f) => f.name)) }
  }, [me, form, id])
  if (error) return <Wrong>{error}</Wrong>
  if (!was) return <Waiting />
  const asked = form.fields.filter(
    (f) => of.fields[f] && !(f in given) && (!form.only[f] || mine(me, form.only[f])) && (!was.may || was.may.has(f)),
  )
  const start = Object.fromEntries(asked.map((f) => [f, drafted(of.fields[f]!, was.row?.[f])]))
  const send = async (draft: Draft) => {
    const values: Record<string, unknown> = {}
    for (const f of asked) {
      // What is not changed is not sent, and what is not filled in left out.
      if (id ? draft[f] !== start[f] : draft[f] !== "") values[f] = parsed(of.fields[f]!, draft[f]!)
    }
    for (const [f, text] of Object.entries(given)) {
      if (of.fields[f]) values[f] = parsed(of.fields[f], text)
    }
    for (const [f, v] of Object.entries(form.preset)) {
      const field = of.fields[f]
      if (v === "now") values[f] = seconds()
      else if (v === "caller") values[f] = field?.type === "person" ? `human:${me.id}` : me.id
      else if (field) values[f] = parsed(field, v)
    }
    if (!was.row) return done((await byName(me).create(form.model, values)).id)
    if (Object.keys(values).length) await byName(me).update(form.model, was.row.id, values, at(form.model, was.row))
    done(was.row.id)
  }
  const fields = Object.fromEntries(asked.map((f) => [f, of.fields[f]!]))
  return (
    <Asked fields={fields} start={start} send="Save" action={id ? "update" : "create"} onSend={send} cancel={cancel}>
      {asked.length ? null : <p className="text-sm text-quiet">{`Nothing to fill in: ${words(of.name)}.`}</p>}
    </Asked>
  )
}

/** A form of `fields`, which gives what was typed. */
export function Asked({ fields, start = {}, send, action, onSend, cancel, children }: {
  fields: Record<string, Field>
  start?: Draft
  send: string
  action?: string
  onSend: (draft: Draft) => Promise<unknown>
  cancel?: () => void
  children?: ReactNode
}) {
  const [typed, setTyped] = useState<Draft>({})
  const draft = useMemo(() => {
    const empty = Object.entries(fields).map(([f, x]) => [f, x.type === "yes_no" ? "false" : ""])
    const known = Object.entries(start).filter(([, v]) => v !== "")
    return { ...Object.fromEntries(empty), ...Object.fromEntries(known), ...typed } as Draft
  }, [fields, start, typed])
  return (
    <Form send={send} action={action} onSend={() => onSend(draft)} cancel={cancel}>
      {Object.entries(fields).map(([f, field]) => (
        <Input
          key={f}
          name={f}
          field={field}
          value={draft[f] ?? ""}
          onChange={(v) => setTyped({ ...typed, [f]: v })}
        />
      ))}
      {children}
    </Form>
  )
}
