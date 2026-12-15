import { NextResponse } from "next/server";
import { getServerToken } from "@/lib/auth/session";
import { getGraphqlEndpoint } from "@/lib/graphql/client";
import { withForwardedClientIpHeaders } from "@/lib/http/client-ip-headers";

const REQUEST_TIMEOUT_MS = 15_000;
const CLIENT_CLOSED_REQUEST = 499;

/** Sends a browser request to a path of Atom's HTTP API, as the signed-in caller. */
export async function proxyToBackend(request: Request, pathname: string) {
  const token = await getServerToken();
  if (!token) {
    return NextResponse.json(
      { errors: [{ message: "missing authentication" }] },
      { status: 401 },
    );
  }

  const backend = new URL(getGraphqlEndpoint());
  backend.pathname = pathname;
  backend.search = new URL(request.url).search;

  let response: Response;
  try {
    response = await fetch(backend, {
      method: request.method,
      headers: withForwardedClientIpHeaders(request, {
        accept: request.headers.get("accept") ?? "application/json",
        authorization: `Bearer ${token}`,
        "content-type":
          request.headers.get("content-type") ?? "application/json",
      }),
      body: request.method === "GET" ? undefined : request.body,
      duplex: "half",
      signal: AbortSignal.any([
        request.signal,
        AbortSignal.timeout(REQUEST_TIMEOUT_MS),
      ]),
    } as RequestInit & { duplex: "half" });
  } catch (error) {
    if (isRequestAbort(error)) {
      return new NextResponse(null, { status: CLIENT_CLOSED_REQUEST });
    }
    throw error;
  }

  return new NextResponse(response.body, {
    status: response.status,
    headers: {
      "content-type":
        response.headers.get("content-type") ?? "application/json",
    },
  });
}

function isRequestAbort(error: unknown) {
  if (!(error instanceof Error || error instanceof DOMException)) {
    return false;
  }
  return ["AbortError", "TimeoutError", "ResponseAborted"].includes(error.name);
}
