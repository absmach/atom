import { getServerToken } from "@/lib/auth/session";
import { getBackendBaseUrl } from "@/lib/graphql/client";
import { withForwardedClientIpHeaders } from "@/lib/http/client-ip-headers";

const uuid = "[0-9a-fA-F]{8}(?:-[0-9a-fA-F]{4}){3}-[0-9a-fA-F]{12}";
const control = new RegExp(
  `^(?:definitions(?:/${uuid}(?:/runs)?)?|runs/${uuid}/(?:approve|reject|cancel))$`,
);
const file = new RegExp(`^files(?:/${uuid})?$`);

// A narrow user-session proxy. No runner routes, credential forwarding from
// the caller, arbitrary upstream paths or browser-readable auth tokens.
async function proxy(
  request: Request,
  context: { params: Promise<{ path: string[] }> },
) {
  if (process.env.ATOM_AGENTS_ENABLED !== "true")
    return new Response(null, { status: 404 });
  const token = await getServerToken();
  if (!token)
    return Response.json({ error: "Sign in again." }, { status: 401 });
  const path = (await context.params).path.join("/");
  const files = file.test(path);
  if (
    files &&
    !(path === "files"
      ? request.method === "POST"
      : ["GET", "DELETE"].includes(request.method))
  )
    return new Response(null, { status: 405 });
  const url = new URL(request.url);
  const tenant = url.searchParams.get("tenant_id") ?? "";
  if (!new RegExp(`^${uuid}$`).test(tenant) || (!files && !control.test(path)))
    return new Response(null, { status: 404 });
  if (
    request.method !== "GET" &&
    (request.headers.get("x-atom-digest") !== "1" ||
      request.headers.get("sec-fetch-site") === "cross-site")
  )
    return new Response(null, { status: 403 });
  const upstream = new URL(
    `${getBackendBaseUrl()}/${files ? "" : "v1/agents/"}${path}`,
  );
  if (!files || path === "files")
    upstream.searchParams.set("tenant_id", tenant);
  if (path === "files")
    upstream.searchParams.set(
      "name",
      url.searchParams.get("name") ?? "Document",
    );
  const type = request.headers.get("content-type") || "application/json";
  if (
    files &&
    request.method === "POST" &&
    !["text/plain", "text/markdown"].includes(type)
  )
    return new Response(null, { status: 415 });
  const response = await fetch(upstream, {
    method: request.method,
    headers: withForwardedClientIpHeaders(request, {
      "content-type": type,
      authorization: `Bearer ${token}`,
    }),
    body: request.method === "GET" ? undefined : request.body,
    duplex: "half",
    cache: "no-store",
    redirect: "error",
    signal: AbortSignal.any([request.signal, AbortSignal.timeout(20000)]),
  } as RequestInit & { duplex: "half" });
  const download = files && request.method === "GET" && response.ok;
  return new Response(response.body, {
    status: response.status,
    headers: {
      "cache-control": "private, no-store",
      "content-type": download
        ? "application/octet-stream"
        : "application/json",
      "x-content-type-options": "nosniff",
      ...(download ? { "content-disposition": "attachment" } : {}),
    },
  });
}
export { proxy as GET, proxy as PUT, proxy as POST, proxy as DELETE };
