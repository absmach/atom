// What a record's page holds besides its own fields: the records that belong
// to it, and the sets of people or things it has.
import { useState } from "react"
import { at, byName, list, mine, nameOf, type Row, useAsk, useMe } from "../api"
import { Link } from "../address"
import { Button, button, Card, useDoing, Waiting, Wrong } from "../kit"
import { model, plan, words } from "../plan"
import { Records } from "../values"
import { RowActions } from "./actions"
import { RecordForm } from "./form"
import { Table } from "./list"

/** The records of `model` that belong to `parent`. */
export function Part({ model: name, parent }: { model: string; parent: { model: string; id: string } }) {
  const me = useMe()
  const of = model(name)
  const [adding, setAdding] = useState(false)
  const via = Object.keys(of.fields).find((f) => of.fields[f]?.model === parent.model)
  const page = plan.screens.find((s) => s.kind === "detail" && s.model === name && mine(me, s.roles))
  const forms = [...plan.screens, ...of.forms].filter((s) => s.model === name && mine(me, s.roles))
  const [create, edit] = ["create", "edit"].map((kind) => forms.find((s) => s.kind === kind))
  const like = forms.find((s) => s.kind === "list") ?? page
  const fields = (like?.fields ?? Object.keys(of.fields)).filter(
    (f) =>
      f !== via && f !== of.revision && of.fields[f]?.type !== "json" && of.fields[f]?.model !== (plan.tenant ?? ""),
  )
  // Where a record has a page of its own, that offers them.
  const acts = page ? [] : edit ? ["update", "delete"] : ["delete"]
  const { value, error, again } = useAsk(
    () => list(me, name, fields.slice(0, 6), { where: via ? { [via]: parent.id } : {}, limit: 200, actions: acts }),
    [me, name, parent.id],
  )
  if (error) return <Wrong>{error}</Wrong>
  if (!value) return <Waiting />
  const added = () => {
    setAdding(false)
    again()
  }
  const given = via ? { [via]: parent.id } : {}
  return (
    <Card data-part={name}>
      <header className="flex items-center justify-between gap-3">
        <h2 className="text-base">{words(of.name)}</h2>
        {!create || adding ? null : page ? (
          <Link to={`/${create.id}?${new URLSearchParams(given)}`} data-action="create" className={button("quiet")}>
            Add
          </Link>
        ) : (
          <Button data-action="create" onClick={() => setAdding(true)}>
            Add
          </Button>
        )}
      </header>
      {create && adding ? (
        <RecordForm form={create} given={given} done={added} cancel={() => setAdding(false)} />
      ) : null}
      {value.items.length ? (
        <Table
          of={name}
          rows={value.items}
          fields={fields.slice(0, 6)}
          to={page ? (r) => `/${page.id}/${r.id}` : undefined}
          more={
            acts.length
              ? (r) => <RowActions of={name} row={r} allowed={value.allowed?.[r.id]} done={again} />
              : undefined
          }
        />
      ) : (
        <p className="text-sm text-quiet">None yet.</p>
      )}
    </Card>
  )
}

/** Who or what is in a set of `row`, and changes of it. */
export function Members({ of, row, field, offered }: { of: string; row: Row; field: string; offered: boolean }) {
  const me = useMe()
  const { model: target, through } = model(of).sets[field]!
  const { busy, wrong, run } = useDoing()
  const { value, error, again } = useAsk(async () => {
    const may = offered && (await me.atom.check(of as never, row.id, `update.${field}` as never))
    const { items } = await byName(me).members(of, row.id, field, { limit: 200 })
    const ids = items.map((i) => i.id)
    const named = ids.length ? (await list(me, target, [], { where: { id: ids }, limit: 200 })).items : []
    return { may, all: ids.map((id) => named.find((r) => r.id === id) ?? { id }) }
  }, [me, of, row, field])
  if (error) return <Wrong>{error}</Wrong>
  if (!value) return <Waiting />
  const change = (how: "add" | "remove", member: string) =>
    void run(() => byName(me)[how](of, row.id, field, member, at(of, row)).then(again))
  return (
    <Card data-part={through}>
      <h2 className="text-base">{words(field)}</h2>
      <ul className="flex flex-wrap gap-2">
        {value.all.length ? null : <li className="text-sm text-quiet">Nobody yet.</li>}
        {value.all.map((r) => (
          <li key={r.id} className="flex items-center gap-1 rounded-full bg-soft py-1 pr-1.5 pl-3 text-sm">
            {r.id === me.id ? "You" : nameOf(target, r)}
            {value.may ? (
              <button
                type="button"
                disabled={busy}
                aria-label={`Take ${nameOf(target, r)} out`}
                className="size-5 rounded-full text-quiet hover:text-danger"
                onClick={() => change("remove", r.id)}
              >
                ×
              </button>
            ) : null}
          </li>
        ))}
      </ul>
      {value.may ? (
        <div data-action={field} className="max-w-xs">
          <Records
            model={target}
            aria-label={`Add to ${words(field).toLowerCase()}`}
            className="w-full rounded-look border border-line bg-card px-3 py-2 text-sm"
            value=""
            onPick={(id) => id && change("add", id)}
          />
        </div>
      ) : null}
      <Wrong>{wrong}</Wrong>
    </Card>
  )
}
