// Every call to Atom, which is under /atom at the UI's own address.

export type Row = Record<string, unknown> & { id: string };

export class SignedOut extends Error {}

async function call(path: string, body?: unknown, method = "POST") {
  const send = () =>
    fetch(`/atom${path}`, {
      method,
      headers: { "content-type": "application/json" },
      body: body === undefined ? undefined : JSON.stringify(body),
    });
  let answer = await send();
  if (answer.status === 401 && path !== "/auth/login") {
    const again = await navigator.locks.request("atom-refresh", () =>
      fetch("/atom/auth/refresh", { method: "POST" }),
    );
    if (!again.ok) throw new SignedOut();
    answer = await send();
  }
  if (!answer.ok) {
    const { error } = await answer.json().catch(() => ({ error: "" }));
    throw new Error(error || "That did not work");
  }
  return answer.status === 204 ? null : answer.json();
}

export const signIn = (identifier: string, secret: string) =>
  call("/auth/login", { identifier, secret });
export const signOut = () => call("/auth/logout");

let tenant: Promise<string> | null = null;
function here() {
  tenant ??= call("/tenants", undefined, "GET").then(
    (t: { items: { id: string }[] }) => t.items[0].id,
  );
  tenant.catch(() => {
    tenant = null;
  });
  return tenant;
}

export async function list(model: string, more: object = {}): Promise<Row[]> {
  const input = { model, tenant_id: await here(), limit: 12, ...more };
  return (await call("/app/list", input)).items;
}
