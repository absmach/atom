import type { AppFunction, Operation } from "./atom"

export const renew: Operation<"Note.renew_script"> = async ({ db, target, caller }, { title }) => {
  const note = await db.Note.get(target)
  await db.Note.update(target, { title })
  return db.Note.create({ title: note.title, made: note.made, owner: caller.id })
}

export const put: Operation<"Stock.put_script"> = async ({ db, target, caller }) => {
  const stock = await db.Stock.get(target)
  await db.Stock.update(target, { left: { add: 1n } })
  return db.Note.create({ title: stock.name, made: 0n, owner: caller.id })
}

export const send: AppFunction<"Note.send"> = async ({ db, target, fetch, run }, { title, wait }) => {
  const note = await db.Note.get(target)
  const answer = await fetch(`http://localhost:47811/${wait}`, { json: { title: note.title } })
  await run("Note.renew", target, { title })
  return { heard: answer.text() }
}

export const tell: AppFunction<"Note.tell"> = async ({ fetch }) => {
  const answer = await fetch("http://localhost:47811/200", { json: {} })
  return answer.ok
}
