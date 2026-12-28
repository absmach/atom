import { allows, byName, get, mine, nameOf, useAsk, useMe } from "../api"
import { go } from "../address"
import { Failed, Page, Waiting } from "../kit"
import { model, plan, type Screen, words } from "../plan"
import { Value } from "../values"
import { Delete, EditLink, Operation } from "./actions"
import { useShown } from "./list"
import { Members, Part } from "./parts"
import { Sharing } from "./sharing"

export function Detail({ screen, id }: { screen: Screen; id: string }) {
  const me = useMe()
  const name = screen.model
  const of = model(name)
  const fields = useShown(screen)
  const record = useAsk(async () => {
    const [row, access] = await Promise.all([get(me, name, id, fields), byName(me).access(name, id)])
    return { row, access }
  }, [me, name, id])
  if (record.error) return <Failed>{record.error}</Failed>
  if (!record.value) return <Waiting />
  const { row, access } = record.value
  if (!row) return <Page screen="none" title={`This ${of.name} is not there, or not yours to see`} />
  const may = (action: string, ask = action) => mine(me, screen.actions[action]) && allows(access, ask)
  const list = plan.screens.find((s) => s.kind === "list" && s.model === name && mine(me, s.roles))
  const own = Object.keys(screen.actions).filter((a) => a in of.operations && may(a))
  // The page of a set shows who is in it, not the records that say so.
  const kept = new Set(Object.values(of.sets).map((s) => s.through))
  const title = of.label && fields.includes(of.label) ? of.label : null
  return (
    <Page
      screen={screen.id}
      title={title ? <span data-field={title}>{nameOf(name, row)}</span> : screen.title}
      actions={
        <>
          {own.map((a) => (
            <Operation key={a} of={name} row={row} action={a} done={record.again} />
          ))}
          {may("share", "manage_access") ? <Sharing of={name} id={id} /> : null}
          {may("delete") ? <Delete of={name} row={row} done={() => go(`/${list?.id ?? ""}`)} /> : null}
          {may("update") ? <EditLink of={name} id={id} /> : null}
        </>
      }
    >
      <dl className="grid gap-x-8 gap-y-4 rounded-look border border-line bg-card p-4 sm:grid-cols-2 sm:p-5">
        {fields
          .filter((f) => f !== title)
          .map((f) => (
            <div key={f} data-field={f} className="min-w-0">
              <dt className="text-xs text-quiet">{words(f)}</dt>
              <dd className="mt-0.5 text-sm">
                <Value of={name} row={row} name={f} />
              </dd>
            </div>
          ))}
      </dl>
      {Object.entries(of.sets).map(([field, set]) =>
        screen.actions[field] || screen.parts.includes(set.through) ? (
          <Members key={field} of={name} row={row} field={field} offered={mine(me, screen.actions[field])} />
        ) : null,
      )}
      {screen.parts
        .filter((p) => !kept.has(p))
        .map((p) => (
          <Part key={p} model={p} parent={{ model: name, id }} />
        ))}
    </Page>
  )
}
