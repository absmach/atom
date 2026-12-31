import { type ReactNode, useEffect, useState } from "react"
import { Link } from "../address"
import { list, mine, nameOf, type Row, useAsk, useMe } from "../api"
import { Button, button, Empty, Failed, INPUT, Page, Waiting } from "../kit"
import { model, plan, type Screen, words } from "../plan"
import { Value } from "../values"
import { RowActions } from "./actions"

const PAGE = 50
/** How long to wait for the next key before asking. */
const PAUSE = 250

/** The fields of `screen` that I may see. */
export function useShown(screen: Screen): string[] {
  const me = useMe()
  return screen.fields.filter((f) => !screen.only[f] || mine(me, screen.only[f]))
}

export function List({ screen }: { screen: Screen }) {
  const me = useMe()
  const of = model(screen.model)
  const fields = useShown(screen)
  const [typed, setTyped] = useState("")
  const [search, setSearch] = useState("")
  const [sort, setSort] = useState<{ field: string; desc: boolean }>()
  const [limit, setLimit] = useState(PAGE)
  useEffect(() => {
    const later = setTimeout(() => setSearch(typed.trim()), PAUSE)
    return () => clearTimeout(later)
  }, [typed])
  const acts = ["update", "delete"].filter((a) => mine(me, screen.actions[a]))
  const query = { search: search || undefined, sort, limit, actions: acts }
  const { value, error, again } = useAsk(() => list(me, screen.model, fields, query), [me, search, sort, limit])
  const open = (kind: string) => plan.screens.find((s) => s.kind === kind && s.model === screen.model && mine(me, s.roles))
  const [page, add] = [open("detail"), open("create")]
  if (error) return <Failed>{error}</Failed>
  if (!value) return <Waiting />
  return (
    <Page
      screen={screen.id}
      title={screen.title}
      actions={
        add && mine(me, screen.actions.create) ? (
          <Link to={`/${add.id}`} data-action="create" className={button("main")}>
            {add.title}
          </Link>
        ) : null
      }
    >
      {screen.actions.search ? (
        <input
          type="search"
          data-action="search"
          aria-label={`Search ${screen.title}`}
          placeholder="Search"
          className={`${INPUT} max-w-sm`}
          value={typed}
          onChange={(e) => setTyped(e.target.value)}
        />
      ) : null}
      {value.items.length === 0 ? (
        <Empty>{search ? `Nothing found for “${search}”.` : `No ${screen.title.toLowerCase()} yet.`}</Empty>
      ) : (
        <Table
          of={screen.model}
          rows={value.items}
          fields={fields}
          to={page ? (r) => `/${page.id}/${r.id}` : undefined}
          sort={{ by: sort, set: setSort, no: (f) => of.fields[f]?.type === "json" }}
          more={
            acts.length
              ? (r) => <RowActions of={screen.model} row={r} allowed={value.allowed?.[r.id]} done={again} />
              : undefined
          }
        />
      )}
      {value.next ? (
        <Button className="w-full" onClick={() => setLimit(limit + PAGE)}>
          Show more
        </Button>
      ) : null}
    </Page>
  )
}

interface Sorting {
  by?: { field: string; desc: boolean }
  set: (by: { field: string; desc: boolean }) => void
  /** What no list is sorted by. */
  no: (field: string) => boolean
}

export function Table({ of, rows, fields, to, sort, more }: {
  of: string
  rows: Row[]
  fields: string[]
  /** The page of a record. */
  to?: (row: Row) => string
  sort?: Sorting
  more?: (row: Row) => ReactNode
}) {
  return (
    <div className="overflow-x-auto rounded-look border border-line bg-card">
      <table className="w-full text-left text-sm">
        <thead className="border-b border-line text-xs text-quiet">
          <tr>
            {fields.map((f) => {
              const desc = sort?.by?.field === f ? sort.by.desc : undefined
              return (
                <th
                  key={f}
                  data-field={f}
                  aria-sort={desc === undefined ? undefined : desc ? "descending" : "ascending"}
                  className="px-4 py-3 font-medium whitespace-nowrap"
                >
                  {sort && !sort.no(f) ? (
                    <button type="button" onClick={() => sort.set({ field: f, desc: desc === false })}>
                      {words(f)} {desc === undefined ? "" : desc ? "↓" : "↑"}
                    </button>
                  ) : (
                    words(f)
                  )}
                </th>
              )
            })}
            {more ? <th aria-label="Actions" /> : null}
          </tr>
        </thead>
        <tbody className="divide-y divide-line">
          {rows.map((r) => (
            <tr key={r.id} className="transition-colors hover:bg-soft/50">
              {fields.map((f, i) => (
                <td key={f} className="max-w-80 min-w-24 px-4 py-3">
                  {i === 0 && to ? (
                    <Link to={to(r)} className="font-medium hover:text-primary">
                      {model(of).fields[f]?.type === "record" ? nameOf(of, r) : <Value of={of} row={r} name={f} />}
                    </Link>
                  ) : (
                    <Value of={of} row={r} name={f} />
                  )}
                </td>
              ))}
              {more ? <td className="px-4 py-2 text-right">{more(r)}</td> : null}
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  )
}
