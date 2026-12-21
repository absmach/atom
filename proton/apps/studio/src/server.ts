/** The project's server: `proton-server`, which served this page. */

const KEY = "proton-token";

/** The token comes behind the address's `#`. It is kept for this tab, so
 * that a reload still has it, and taken out of the address. */
function takeToken() {
  const said = new URLSearchParams(location.hash.slice(1)).get("token");
  if (said) {
    sessionStorage.setItem(KEY, said);
    history.replaceState(null, "", location.pathname + location.search);
  }
  return said ?? sessionStorage.getItem(KEY) ?? "";
}

export const token = takeToken();

export class ServerError extends Error {
  constructor(
    message: string,
    readonly status: number,
  ) {
    super(message);
  }
}

export function send(path: string, init: RequestInit = {}) {
  const headers = new Headers(init.headers);
  headers.set("authorization", `Bearer ${token}`);
  if (init.body) headers.set("content-type", "application/json");
  return fetch(`/api${path}`, { ...init, headers });
}

export async function ask<T>(
  path: string,
  init: { method?: string; body?: unknown; signal?: AbortSignal } = {},
): Promise<T> {
  const response = await send(path, {
    method: init.method ?? (init.body === undefined ? "GET" : "POST"),
    body: init.body === undefined ? undefined : JSON.stringify(init.body),
    signal: init.signal,
  });
  const answer = await response.json().catch(() => null);
  if (!response.ok) {
    throw new ServerError(
      response.status === 401
        ? "This page has no token. Open the address that Proton printed."
        : (answer?.error ?? `The server answered ${response.status}`),
      response.status,
    );
  }
  return answer as T;
}

export type News = {
  what:
    | "project"
    | "screens"
    | "database"
    | "run"
    | "terminals"
    | "agent"
    | "notes"
    | "all";
  more: unknown;
};

/** The messages in a stream of server-sent events, and what is left of it. */
export function parseNews(text: string): { news: News[]; rest: string } {
  const parts = text.split("\n\n");
  const rest = parts.pop() ?? "";
  const news = parts.flatMap((part) => {
    const data = part
      .split("\n")
      .filter((line) => line.startsWith("data:"))
      .map((line) => line.slice(5).trim())
      .join("\n");
    return data ? [JSON.parse(data) as News] : [];
  });
  return { news, rest };
}

/** Hear what changes until `signal`. An `EventSource` cannot say a token, so
 * this reads the stream itself. */
export async function listen(
  hear: (news: News) => void,
  connected: (yes: boolean) => void,
  signal: AbortSignal,
) {
  while (!signal.aborted) {
    try {
      const response = await send("/events", { signal });
      if (response.status === 401) return connected(false);
      if (!response.ok || !response.body) throw new Error("no events");
      connected(true);
      // Whatever changed while nobody listened.
      hear({ what: "all", more: null });
      const reader = response.body
        .pipeThrough(new TextDecoderStream())
        .getReader();
      let text = "";
      for (;;) {
        const { done, value } = await reader.read();
        if (done) break;
        const read = parseNews(text + value);
        text = read.rest;
        for (const news of read.news) hear(news);
      }
    } catch {
      if (signal.aborted) return;
    }
    connected(false);
    await new Promise((resolve) => setTimeout(resolve, 1000));
  }
}
