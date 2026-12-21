export type Prefill = { identifier: string; password: string };

const OWN_MACHINE = new Set(["localhost", "127.0.0.1", "[::1]"]);

/**
 * What the sign-in form starts with when `proton run` or Proton Studio opens
 * this page for a person of a development database. It comes after the `#`,
 * which browsers send to no server, and only counts on this machine.
 */
export function prefillFrom({ hostname, hash }: Location): Prefill | undefined {
  if (!OWN_MACHINE.has(hostname)) return undefined;
  const given = new URLSearchParams(hash.slice(1));
  const identifier = given.get("as");
  const password = given.get("password");
  return identifier && password ? { identifier, password } : undefined;
}
