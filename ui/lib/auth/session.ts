/** Who is signed in, as Atom says: the cookie itself is not for scripts. */
export type Session = {
  entityId: string;
  tenantId: string | null;
  sessionId: string | null;
  expiresAt: string | null;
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
  if (response.status === 401) return null;
  if (!response.ok) throw await failure(response);
  return ((await response.json()) as { session: Session }).session;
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

function ask(path: string, init: RequestInit = {}) {
  return fetch(path, { ...init, credentials: "same-origin" });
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
