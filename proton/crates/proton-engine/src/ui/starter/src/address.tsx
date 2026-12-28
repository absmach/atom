// Where the person is: the address says it all, the tenant too.
import { type AnchorHTMLAttributes, useSyncExternalStore } from "react"

const listen = (told: () => void) => {
  addEventListener("popstate", told)
  return () => removeEventListener("popstate", told)
}

export function useAddress(): { screen: string; id: string; query: URLSearchParams } {
  const at = useSyncExternalStore(listen, () => location.pathname + location.search)
  const { pathname, searchParams } = new URL(at, location.origin)
  const [, screen = "", id = ""] = pathname.split("/")
  return { screen, id: decodeURIComponent(id), query: searchParams }
}

/** `path` in the tenant that is open. */
function within(path: string): string {
  const to = new URL(path, location.origin)
  const tenant = new URLSearchParams(location.search).get("tenant")
  if (tenant && !to.searchParams.has("tenant")) to.searchParams.set("tenant", tenant)
  return to.pathname + to.search
}

export function go(path: string, { replace = false } = {}): void {
  history[replace ? "replaceState" : "pushState"](null, "", within(path))
  dispatchEvent(new PopStateEvent("popstate"))
  scrollTo(0, 0)
}

export function Link({ to, ...rest }: { to: string } & AnchorHTMLAttributes<HTMLAnchorElement>) {
  return (
    <a
      {...rest}
      href={within(to)}
      onClick={(e) => {
        if (e.metaKey || e.ctrlKey || e.shiftKey || e.button !== 0) return
        e.preventDefault()
        go(to)
      }}
    />
  )
}
