// The shell: who is signed in, in which tenant, and which screen is open.
import { Component, type ReactNode, useEffect, useState } from "react"
import { go, Link, useAddress } from "./address"
import { type Me, MeContext, mine, nobody, onSignedOut, useAsk, useMe } from "./api"
import { General } from "./general"
import { Button, Failed, Form, INPUT, Page, Waiting } from "./kit"
import { own } from "./own"
import { plan } from "./plan"

export function App() {
  const session = useAsk(() => nobody.session(), [])
  const [out, setOut] = useState(false)
  useEffect(() => onSignedOut(() => setOut(true)), [])
  if (session.error) return <Failed>{session.error}</Failed>
  if (session.value === undefined) return <Waiting />
  const signedIn = () => {
    setOut(false)
    session.again()
  }
  return (
    <>
      {out || !session.value ? <SignIn done={signedIn} /> : null}
      {/* What the person typed is still there after signing in again. */}
      {session.value ? (
        <div hidden={out}>
          <Inside key={session.value.entityId} id={session.value.entityId} />
        </div>
      ) : null}
    </>
  )
}

function SignIn({ done }: { done: () => void }) {
  const [who, setWho] = useState("")
  const [secret, setSecret] = useState("")
  return (
    <main data-screen="sign-in" className="mx-auto max-w-sm animate-in space-y-6 px-4 py-24">
      <h1 className="text-2xl">Sign in</h1>
      <Form send="Sign in" onSend={() => nobody.signIn(who, secret).then(done)}>
        <label className="block space-y-1.5 text-sm font-medium">
          <span>Name or email</span>
          <input
            className={INPUT}
            type="text"
            autoComplete="username"
            required
            value={who}
            onChange={(e) => setWho(e.target.value)}
          />
        </label>
        <label className="block space-y-1.5 text-sm font-medium">
          <span>Password</span>
          <input
            className={INPUT}
            type="password"
            autoComplete="current-password"
            required
            value={secret}
            onChange={(e) => setSecret(e.target.value)}
          />
        </label>
      </Form>
    </main>
  )
}

async function whoIs(id: string, asked: string | null): Promise<Me> {
  const everyone = plan.everyone ? ["member"] : []
  if (!plan.tenant) return { id, atom: nobody, roles: everyone, tenant: null, tenants: [] }
  const tenants = await nobody.tenants()
  const tenant = tenants.find((t) => t.id === asked) ?? tenants[0] ?? null
  if (!tenant) return { id, atom: nobody, roles: [], tenant, tenants }
  const roles = [...(await nobody.roles(tenant.id)), ...everyone]
  return { id, atom: nobody.in(tenant.id), roles, tenant, tenants }
}

function Inside({ id }: { id: string }) {
  const tenant = useAddress().query.get("tenant")
  const { value: me, error } = useAsk(() => whoIs(id, tenant), [id, tenant])
  if (error) return <Failed>{error}</Failed>
  if (!me) return <Waiting />
  return (
    <MeContext value={me}>
      <Menu />
      <Guard key={location.pathname}>
        <Open key={me.tenant?.id} />
      </Guard>
    </MeContext>
  )
}

function Menu() {
  const me = useMe()
  const { screen } = useAddress()
  const lists = plan.screens.filter((s) => s.kind === "list" && mine(me, s.roles))
  return (
    <header className="sticky top-0 z-10 border-b border-line bg-card/90 backdrop-blur">
      <div className="mx-auto flex max-w-5xl flex-wrap items-center gap-x-6 gap-y-1 px-4 py-2.5 sm:px-6">
        {me.tenants.length > 1 ? (
          <select
            aria-label={plan.tenant ?? "Tenant"}
            className="max-w-48 rounded-look bg-transparent py-1 font-semibold"
            value={me.tenant?.id}
            onChange={(e) => go(`/?tenant=${e.target.value}`)}
          >
            {me.tenants.map((t) => (
              <option key={t.id} value={t.id}>
                {t.name}
              </option>
            ))}
          </select>
        ) : (
          <strong>{me.tenant?.name ?? "Home"}</strong>
        )}
        <nav className="order-last flex w-full gap-1 overflow-x-auto sm:order-none sm:w-auto sm:flex-1">
          {lists.map((s) => (
            <Link
              key={s.id}
              to={`/${s.id}`}
              aria-current={s.id === screen ? "page" : undefined}
              className="rounded-look px-3 py-1.5 text-sm whitespace-nowrap text-quiet transition hover:text-text aria-[current]:bg-soft aria-[current]:font-medium aria-[current]:text-text"
            >
              {s.title}
            </Link>
          ))}
        </nav>
        <Button className="ml-auto" onClick={() => nobody.signOut().finally(() => location.assign("/"))}>
          Sign out
        </Button>
      </div>
    </header>
  )
}

function Open() {
  const me = useMe()
  const { screen: at, id } = useAddress()
  const first = plan.screens.find((s) => s.kind === "list" && mine(me, s.roles))
  const home = at === "" && first !== undefined
  useEffect(() => {
    if (home) go(`/${first.id}`, { replace: true })
  }, [home, first])
  if (home) return <Waiting />
  const screen = plan.screens.find((s) => s.id === at && mine(me, s.roles))
  if (!screen) {
    return (
      <Page screen="none" title="There is nothing here for you">
        <p className="text-quiet">This page is not there, or it is for someone else.</p>
      </Page>
    )
  }
  const Own = own[screen.id]
  const key = `${screen.id}/${id}`
  return Own ? <Own key={key} id={id} /> : <General key={key} screen={screen} id={id} />
}

/** A screen that breaks says so, and leaves the menu. */
class Guard extends Component<{ children: ReactNode }, { error?: Error }> {
  state: { error?: Error } = {}
  static getDerivedStateFromError(error: Error) {
    return { error }
  }
  render() {
    return this.state.error ? <Failed>{this.state.error.message}</Failed> : this.props.children
  }
}
