// What every screen is made of: change the look here and in theme.css.
import { type ButtonHTMLAttributes, type FormEvent, type ReactNode, useEffect, useRef, useState } from "react"
import { said } from "./api"

const BUTTON =
  "inline-flex items-center justify-center gap-2 rounded-look px-3.5 py-2 text-sm font-medium transition active:scale-[0.98] disabled:opacity-50"
const LOOKS = {
  main: `${BUTTON} bg-primary text-white hover:brightness-110`,
  quiet: `${BUTTON} border border-line bg-card hover:bg-soft`,
  danger: `${BUTTON} border border-line bg-card text-danger hover:border-danger`,
}
type Look = keyof typeof LOOKS
/** For a link that looks like a button. */
export const button = (look: Look): string => LOOKS[look]

export function Button({ look = "quiet", ...rest }: { look?: Look } & ButtonHTMLAttributes<HTMLButtonElement>) {
  return <button type="button" {...rest} className={`${LOOKS[look]} ${rest.className ?? ""}`} />
}

export const INPUT =
  "w-full rounded-look border border-line bg-card px-3 py-2 text-base transition focus:border-primary sm:text-sm"

export function Page({ screen, title, actions, children }: {
  /** Its id in the plan, which the browser check looks for. */
  screen: string
  title: ReactNode
  actions?: ReactNode
  children?: ReactNode
}) {
  return (
    <main data-screen={screen} className="mx-auto w-full max-w-5xl animate-in space-y-6 px-4 py-8 sm:px-6">
      <header className="flex flex-wrap items-center justify-between gap-3">
        <h1 className="min-w-0 text-2xl wrap-anywhere">{title}</h1>
        <div className="flex flex-wrap gap-2">{actions}</div>
      </header>
      {children}
    </main>
  )
}

export const Card = ({ children, ...rest }: { children: ReactNode; "data-part"?: string }) => (
  <section {...rest} className="space-y-3 rounded-look border border-line bg-card p-4 sm:p-5">
    {children}
  </section>
)

export const Badge = ({ children }: { children: ReactNode }) => (
  <span className="inline-block rounded-full bg-soft px-2.5 py-0.5 text-xs font-medium whitespace-nowrap">{children}</span>
)

export const Empty = ({ children }: { children: ReactNode }) => (
  <p className="rounded-look border border-dashed border-line px-4 py-10 text-center text-sm text-quiet">{children}</p>
)

export const Wrong = ({ children }: { children?: string }) =>
  children ? (
    <p role="alert" className="rounded-look border border-danger/30 bg-danger/5 px-3 py-2 text-sm text-danger">
      {children}
    </p>
  ) : null

/** In the place of a screen that cannot be shown. */
export const Failed = ({ children }: { children: string }) => (
  <div className="mx-auto w-full max-w-5xl animate-in px-4 py-8 sm:px-6">
    <Wrong>{children}</Wrong>
  </div>
)

/** There while something loads, and seen only when it takes long. */
export const Waiting = () => (
  <p role="status" className="animate-in p-8 text-center text-sm text-quiet [animation-delay:400ms] [animation-fill-mode:both]">
    Loading…
  </p>
)

/** Do something once at a time, and keep what went wrong. */
export function useDoing(): { busy: boolean; wrong?: string; run: (what: () => Promise<unknown>) => Promise<void> } {
  const [busy, setBusy] = useState(false)
  const [wrong, setWrong] = useState<string>()
  const run = async (what: () => Promise<unknown>) => {
    setBusy(true)
    setWrong(undefined)
    try {
      await what()
    } catch (e) {
      setWrong(said(e))
    } finally {
      setBusy(false)
    }
  }
  return { busy, wrong, run }
}

/** A form that sends once and says what is wrong beside its button. */
export function Form({ send, onSend, children, action, cancel }: {
  /** What its button says. */
  send: string
  onSend: () => Promise<unknown>
  children?: ReactNode
  /** What it does in the plan. */
  action?: string
  cancel?: () => void
}) {
  const { busy, wrong, run } = useDoing()
  const submit = (e: FormEvent) => {
    e.preventDefault()
    void run(onSend)
  }
  return (
    <form onSubmit={submit} className="space-y-4">
      {children}
      <Wrong>{wrong}</Wrong>
      <div className="flex gap-2">
        <Button look="main" type="submit" disabled={busy} data-action={action}>
          {send}
        </Button>
        {cancel ? <Button onClick={cancel}>Cancel</Button> : null}
      </div>
    </form>
  )
}

/** A dialog over the page, open for as long as it is there. */
export function Dialog({ title, close, children }: { title: string; close: () => void; children: ReactNode }) {
  const dialog = useRef<HTMLDialogElement>(null)
  useEffect(() => dialog.current?.showModal(), [])
  return (
    <dialog
      ref={dialog}
      aria-label={title}
      onClose={close}
      className="m-auto w-[min(28rem,calc(100vw-2rem))] animate-in space-y-4 rounded-look border border-line bg-card p-5 text-text shadow-xl backdrop:bg-black/40"
    >
      <h2 className="text-lg">{title}</h2>
      {children}
    </dialog>
  )
}

/** A button that asks before it does something nobody can undo. */
export function Sure({ children, ask, action, onYes }: {
  children: string
  ask: string
  action: string
  onYes: () => Promise<unknown>
}) {
  const [asking, setAsking] = useState(false)
  return (
    <>
      <Button look="danger" data-action={action} onClick={() => setAsking(true)}>
        {children}
      </Button>
      {asking ? (
        <Dialog title={ask} close={() => setAsking(false)}>
          <Form send={children} onSend={onYes} cancel={() => setAsking(false)} />
        </Dialog>
      ) : null}
    </>
  )
}
