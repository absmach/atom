import { sendForSession } from "@/lib/auth/session";

const KEY = "atom-provider-sign-in";

/** Leaves for `provider` to sign in there, then goes to `next`. */
export function signInWith(provider: string, next: string) {
  // The code that comes back counts only in the browser that asked for it.
  const state = crypto.getRandomValues(new Uint8Array(24)).join("-");
  sessionStorage.setItem(KEY, state);
  const query = new URLSearchParams({ return_to: next, client_state: state });
  window.location.assign(
    `/auth/oauth/${encodeURIComponent(provider)}/start?${query}`,
  );
}

/** Ends what `signInWith` began, with the `code` it came back with. */
export async function finishSignIn(code: string) {
  const state = sessionStorage.getItem(KEY);
  sessionStorage.removeItem(KEY);
  if (!state) throw new Error("Sign-in began in another window. Try again.");
  await sendForSession("/auth/oauth/exchange", { code, client_state: state });
}
