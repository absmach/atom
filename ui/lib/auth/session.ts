/** Who is signed in, as Atom says: the cookie itself is not for scripts. */
export type Session = {
  entityId: string;
  tenantId: string | null;
  sessionId: string | null;
  expiresAt: string | null;
  /** The superadmin who reads as this caller, if one does. */
  viewer?: { entityId: string; name: string; as: string } | null;
  /** Whether the caller may view as others. */
  canViewAs?: boolean;
};

type Listener = () => void;
const listeners = new Set<Listener>();

/** Hear that the session ended, so that the page asks to sign in again. */
export function onSessionEnd(listener: Listener) {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

/** `fetch` from Atom, renewing a session that ran out once. */
export async function atomFetch(path: string, init: RequestInit = {}) {
  const response = await ask(path, init);
  if (response.status !== 401 || !(await renewed())) return response;
  return ask(path, init);
}

/** Whether the session goes on after Atom refused it. */
export async function renewed() {
  if (await renewSession()) return true;
  for (const listener of listeners) listener();
  return false;
}

/** The session, renewed when only its token ran out; null when there is none. */
export async function openSession(): Promise<Session | null> {
  return renewSession();
}

let renewing: Promise<Session | null> | null = null;

/**
 * Renew the session, once whoever asks: a refresh token works a single time,
 * and using it twice ends the session. Another tab may have renewed it
 * already; `until` is when the caller thinks it ends.
 */
export function renewSession(until?: string): Promise<Session | null> {
  renewing ??= alone(async () => {
    const now = await readSession();
    if (now && (!until || (now.expiresAt && now.expiresAt > until))) return now;
    // Without refresh tokens, a session that still holds is made longer.
    if (ended) return null;
    const ways = ["/auth/refresh", ...(now ? ["/auth/session/refresh"] : [])];
    for (const path of ways) {
      const response = await ask(path, { method: "POST" });
      if (response.ok) return readSession();
      if (response.status !== 401) throw await failure(response);
    }
    return null;
  }).finally(() => {
    renewing = null;
  });
  return renewing;
}

/** One tab at a time, where the browser can: only over HTTPS or on localhost. */
function alone<T>(work: () => Promise<T>): Promise<T> {
  return navigator.locks
    ? (navigator.locks.request("atom-session", work) as Promise<T>)
    : work();
}

async function readSession(): Promise<Session | null> {
  const response = await ask("/auth/session");
  ended = false;
  if (response.status === 401) return null;
  if (!response.ok) throw await failure(response);
  const answer = (await response.json()) as {
    session?: Session;
    viewingEnded?: boolean;
  };
  ended = answer.viewingEnded ?? false;
  return answer.session ?? null;
}

let ended = false;

/** Whether nobody is signed in because a viewing has ended. The superadmin's
 * own session is there again after `stopViewing`. */
export function viewingEnded() {
  return ended;
}

/** Read everything as someone for a while, in this whole browser. */
export async function viewAs(entityId: string, reason: string) {
  await sendForSession("/auth/view-as", { entity_id: entityId, reason });
  changedWho();
}

/** Be oneself again. */
export async function stopViewing() {
  await signOut();
  changedWho();
}

const WHO = "atom-viewing";

/** Open the console anew, here and in the other tabs: another caller reads. */
function changedWho() {
  localStorage.setItem(WHO, String(Date.now()));
  window.location.assign(`${import.meta.env.BASE_URL}home`);
}

/** Open this tab anew when another one starts or ends a viewing. */
export function followViewing() {
  const heard = (event: StorageEvent) => {
    if (event.key === WHO) window.location.reload();
  };
  window.addEventListener("storage", heard);
  return () => window.removeEventListener("storage", heard);
}

export type Viewing = {
  viewer_id: string;
  viewer_name: string;
  reason: string;
  created_at: string;
};

/** When the caller was viewed as, latest first. */
export async function viewings(): Promise<Viewing[]> {
  const response = await atomFetch("/auth/view-as");
  if (!response.ok) throw await failure(response);
  return ((await response.json()) as { items: Viewing[] }).items;
}

export async function signIn(identifier: string, secret: string) {
  await sendForSession("/auth/login", { identifier, secret, kind: "password" });
}

export async function signOut() {
  const response = await ask("/auth/logout", { method: "POST" });
  if (!response.ok && response.status !== 401) throw await failure(response);
}

export async function signUp(input: {
  name: string;
  email: string;
  password: string;
}) {
  await sendForSession("/auth/signup", input);
}

/** Have a link sent to `email`; Atom does not say whether anyone has it. */
export async function askPasswordReset(email: string) {
  await sendForSession("/auth/password/reset/request", { email });
}

export async function resetPassword(token: string, password: string) {
  await sendForSession("/auth/password/reset", { token, password });
}

/** Have a link sent to `email` that makes it this account's. Atom does not say
 * when someone else has it. */
export async function askEmailChange(email: string) {
  const response = await atomFetch("/auth/email/change/request", {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ new_email: email }),
  });
  if (!response.ok) throw await failure(response);
}

export async function confirmEmailChange(token: string) {
  await sendForSession("/auth/email/change/confirm", { token });
}

/** `POST body`, without a session to renew. */
export async function sendForSession(path: string, body: object) {
  const response = await ask(path, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify(body),
  });
  if (!response.ok) throw await failure(response);
}

/** Whom this page was opened for, once Atom has said. */
let caller: string | null = null;

/**
 * `fetch` from Atom with the browser's cookie, which says whom the page is for.
 * Atom refuses it once the cookie is somebody else's, and the page opens anew.
 */
export async function ask(path: string, init: RequestInit = {}) {
  const changes = path === "/auth/login" || path === "/auth/logout";
  if (changes) caller = null;
  const headers = new Headers(init.headers);
  if (caller) headers.set("atom-caller", caller);
  const response = await fetch(path, {
    ...init,
    headers,
    credentials: "same-origin",
  });
  const now = response.headers.get("atom-caller");
  if (now && !changes) {
    if (caller && caller !== now) window.location.reload();
    caller ??= now;
  }
  return response;
}

/** Why Atom refused, in its words. */
export async function failure(response: Response) {
  const answer = await response.json().catch(() => null);
  return new Error(
    answer?.error ??
      answer?.errors?.[0]?.message ??
      `Atom answered ${response.status}`,
  );
}
