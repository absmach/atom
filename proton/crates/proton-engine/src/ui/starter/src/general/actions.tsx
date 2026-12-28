// What a person may do with one record.
import { useState } from "react"
import { go, Link } from "../address"
import { allows, at, byName, nameOf, type Row, useAsk, useMe } from "../api"
import { Button, button, Dialog, Sure, useDoing, Wrong } from "../kit"
import { model, plan, words } from "../plan"
import { parsed } from "../values"
import { Asked, RecordForm } from "./form"

const formOf = (of: string, kind: string) =>
  [...plan.screens, ...model(of).forms].find((s) => s.kind === kind && s.model === of)

export function Delete({ of, row, done }: { of: string; row: Row; done: () => void }) {
  const me = useMe()
  const remove = () => byName(me).delete(of, row.id, at(of, row)).then(done)
  return (
    <Sure action="delete" ask={`Delete ${nameOf(of, row)}?`} onYes={remove}>
      Delete
    </Sure>
  )
}

/** Change and delete, right in a row, where Atom allows them on that record. */
export function RowActions({ of, row, acts, done }: { of: string; row: Row; acts: string[]; done: () => void }) {
  const me = useMe()
  const [editing, setEditing] = useState(false)
  const { value: access } = useAsk(() => byName(me).access(of, row.id), [me, of, row])
  const may = (action: string) => acts.includes(action) && allows(access, action)
  const form = formOf(of, "edit")
  const saved = () => {
    setEditing(false)
    done()
  }
  return (
    <span className="inline-flex gap-2">
      {form && may("update") ? (
        <Button data-action="update" onClick={() => setEditing(true)}>
          Edit
        </Button>
      ) : null}
      {may("delete") ? <Delete of={of} row={row} done={done} /> : null}
      {form && editing ? (
        <Dialog title={`Edit ${nameOf(of, row)}`} close={() => setEditing(false)}>
          <div className="text-left whitespace-normal">
            <RecordForm form={form} id={row.id} done={saved} cancel={() => setEditing(false)} />
          </div>
        </Dialog>
      ) : null}
    </span>
  )
}

export const EditLink = ({ of, id }: { of: string; id: string }) => {
  const form = plan.screens.find((s) => s.kind === "edit" && s.model === of)
  return form ? (
    <Link to={`/${form.id}/${id}`} data-action="update" className={button("main")}>
      Edit
    </Link>
  ) : null
}

/** One of the app's own operations: a button, and a form where it asks for something. */
export function Operation({ of, row, action, done }: { of: string; row: Row; action: string; done: () => void }) {
  const me = useMe()
  const { busy, wrong, run } = useDoing()
  const [asking, setAsking] = useState(false)
  const operation = model(of).operations[action]
  if (!operation) return null
  const { input, result } = operation
  const send = async (typed: Record<string, string> = {}) => {
    const given = Object.entries(input).filter(([f]) => typed[f])
    const values = Object.fromEntries(given.map(([f, field]) => [f, parsed(field, typed[f]!)]))
    const made = await byName(me).execute(`${of}.${action}`, row.id, values)
    const page = plan.screens.find((s) => s.kind === "detail" && s.model === result)
    setAsking(false)
    if (made !== row.id && page) go(`/${page.id}/${made}`)
    else done()
  }
  const simple = Object.keys(input).length === 0
  return (
    <>
      <Button data-action={action} disabled={busy} onClick={() => (simple ? void run(send) : setAsking(true))}>
        {words(action)}
      </Button>
      <Wrong>{wrong}</Wrong>
      {asking ? (
        <Dialog title={words(action)} close={() => setAsking(false)}>
          <Asked fields={input} send={words(action)} onSend={send} cancel={() => setAsking(false)} />
        </Dialog>
      ) : null}
    </>
  )
}
