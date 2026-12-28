import { useState } from "react"
import { byName, list, nameOf, useAsk, useMe } from "../api"
import { Button, Dialog, Form, INPUT, Waiting, Wrong } from "../kit"
import { model, words } from "../plan"
import { Records } from "../values"

const PEOPLE = "Human"

/** Who else may see or change a record. */
export function Sharing({ of, id }: { of: string; id: string }) {
  const [open, setOpen] = useState(false)
  return (
    <>
      <Button data-action="share" onClick={() => setOpen(true)}>
        Share
      </Button>
      {open ? (
        <Dialog title={`Share this ${model(of).name}`} close={() => setOpen(false)}>
          <Shares of={of} id={id} />
          <Button onClick={() => setOpen(false)}>Done</Button>
        </Dialog>
      ) : null}
    </>
  )
}

function Shares({ of, id }: { of: string; id: string }) {
  const me = useMe()
  const kinds = model(of).shares
  const [person, setPerson] = useState("")
  const [as, setAs] = useState(kinds[0] ?? "")
  const { value, error, again } = useAsk(async () => {
    const shares = await me.atom.shares(of as never, id)
    const ids = shares.flatMap((s) => s.principal_id ?? [])
    const people = ids.length ? (await list(me, PEOPLE, [], { where: { id: ids } })).items : []
    return shares.map((s) => {
      const who = people.find((p) => p.id === s.principal_id)
      return { id: s.id, as: s.grant ?? "", who: who ? nameOf(PEOPLE, who) : s.group_id ? "A group" : "Someone" }
    })
  }, [me, of, id])
  if (error) return <Wrong>{error}</Wrong>
  if (!value) return <Waiting />
  const share = async () => {
    await byName(me).share(of, id, as, { principal: { type: "human", id: person } })
    setPerson("")
    again()
  }
  return (
    <>
      <ul className="divide-y divide-line text-sm">
        {value.length ? null : <li className="text-quiet">Not shared with anyone.</li>}
        {value.map((s) => (
          <li key={s.id} className="flex items-center justify-between gap-2 py-1.5">
            <span>
              {s.who} <span className="text-quiet">{words(s.as)}</span>
            </span>
            <Button onClick={() => me.atom.unshare(s.id).then(again)}>Stop</Button>
          </li>
        ))}
      </ul>
      <Form send="Share" onSend={share}>
        <div className="flex gap-2">
          <Records model={PEOPLE} aria-label="With whom" className={INPUT} required value={person} onPick={setPerson} />
          <select aria-label="As what" className={INPUT} value={as} onChange={(e) => setAs(e.target.value)}>
            {kinds.map((k) => (
              <option key={k} value={k}>
                {words(k)}
              </option>
            ))}
          </select>
        </div>
      </Form>
    </>
  )
}
