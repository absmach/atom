/** The project's server: `proton-server`, which served this page. */

const KEY = "proton-token";

/** The token comes behind the address's `#`. It is kept for this address,
 * so that a reload and a new tab still have it, and taken out of the address.
 * The server's port is new each run, and no other page on this machine can
 * read what is kept for this one. */
/** Where the token is kept: none where a page may keep nothing. */
const kept = (): Pick<Storage, "getItem" | "setItem" | "removeItem"> =>
  globalThis.localStorage ?? {
    getItem: () => null,
    setItem: () => {},
    removeItem: () => {},
  };

function takeToken() {
  const said = new URLSearchParams(location.hash.slice(1)).get("token");
  if (said) {
    kept().setItem(KEY, said);
    history.replaceState(null, "", location.pathname + location.search);
  }
  return said ?? kept().getItem(KEY) ?? "";
}

export const token = takeToken();

/** Keep a token given by hand: the address Proton printed, or the token. */
export function giveToken(said: string) {
  const text = said.trim();
  const found = /token=([0-9a-f]+)/i.exec(text)?.[1] ?? text;
  if (!/^[0-9a-f]{16,}$/i.test(found)) return false;
  kept().setItem(KEY, found);
  location.reload();
  return true;
}

/** A token the server does not take: another run's. */
export const REFUSED = "proton-token-refused";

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
  init: {
    method?: string;
    body?: unknown;
    signal?: AbortSignal;
    /** Sent still when the page is closed meanwhile. */
    keepalive?: boolean;
  } = {},
): Promise<T> {
  const body = init.body === undefined ? undefined : JSON.stringify(init.body);
  const response = await send(path, {
    method: init.method ?? (body === undefined ? "GET" : "POST"),
    body,
    signal: init.signal,
    // Browsers refuse it for more than 64 KiB.
    keepalive: init.keepalive && new Blob([body ?? ""]).size < 60_000,
  });
  const answer = await response.json().catch(() => null);
  if (response.status === 401) {
    kept().removeItem(KEY);
    window.dispatchEvent(new Event(REFUSED));
  }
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
    | "turns"
    | "tasks"
    | "outside"
    | "cloud"
    | "notes"
    | "review"
    | "made"
    | "release"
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
