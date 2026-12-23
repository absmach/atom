/** Where signing in leads: a page of the console itself, never elsewhere. */
export function afterSignIn(next: string | null) {
  return next?.startsWith("/") && !/^\/[/\\]/.test(next) ? next : "/dashboard";
}

/** `path`, which goes on to `next` in the end. */
export function withNext(path: string, next: string | null) {
  return next ? `${path}?next=${encodeURIComponent(next)}` : path;
}

export function signInPath(from: string) {
  return from === "/" || from === "/dashboard"
    ? "/login"
    : withNext("/login", from);
}
