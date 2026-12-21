/** Where signing in leads: a page of the console itself, never elsewhere. */
export function afterSignIn(next: string | null) {
  return next?.startsWith("/") && !/^\/[/\\]/.test(next) ? next : "/dashboard";
}

export function signInPath(from: string) {
  return from === "/" || from === "/dashboard"
    ? "/login"
    : `/login?next=${encodeURIComponent(from)}`;
}
