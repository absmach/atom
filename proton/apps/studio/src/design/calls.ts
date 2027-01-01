// The calls of operations that Atom has not answered. One of them may have
// been done, so it is asked for again under the key it had: Atom does it once.

import * as React from "react";
import type { Project } from "../project";
import { ask, ServerError } from "../server";

export type Asked = {
  who: string;
  tenant: string;
  operation: string;
  id: string;
  typed: Record<string, string>;
};

export type Call = {
  /** Its retry key. */
  key: string;
  /** Where it was made: `placeOf` the project. */
  place: string;
  asked: Asked;
  /** The same for a person to read. */
  words: string;
  /** When it was first made. Atom knows its key for a day. */
  at: number;
  /** What came in place of an answer, once something did. */
  why?: string;
};

/** What the operation answered with. */
export type Made = { result: unknown };

const KEPT = "proton-calls";
const KNOWN = 23 * 60 * 60 * 1000;

// Kept beyond a reload, for as long as this tab is open.
let calls = read();
const waiting = new Set<string>();
const listeners = new Set<() => void>();

function read(): Call[] {
  try {
    return JSON.parse(sessionStorage.getItem(KEPT) ?? "[]");
  } catch {
    return [];
  }
}

function change(to: Call[]) {
  calls = to;
  try {
    sessionStorage.setItem(KEPT, JSON.stringify(to));
  } catch {
    // A page that may keep nothing has them until it is loaded again.
  }
  for (const heard of listeners) heard();
}

export function forget(key: string) {
  change(calls.filter((c) => c.key !== key));
}

/** A project with the database it uses, which knows the keys. */
export function placeOf(project: Project | undefined) {
  return project ? `${project.database} ${project.dir}` : "";
}

/** The database is made anew: nothing is left of any call. */
export function forgetCalls(place: string) {
  change(calls.filter((c) => c.place !== place));
}

/** What tells one call from another: not the order it was typed in, nor a field
 * that was emptied again, which is sent as one that never had a text. */
export function sameness({ typed, ...rest }: Asked) {
  const said = Object.entries(typed).filter(([, text]) => text);
  return JSON.stringify([
    [rest.who, rest.tenant, rest.operation, rest.id],
    said.sort(([a], [b]) => (a < b ? -1 : 1)),
  ]);
}

/** Make a call. The same one, while it has no answer, is that call again. */
export async function make(
  place: string,
  asked: Asked,
  words: string,
): Promise<Made> {
  const same = sameness(asked);
  const now = Date.now();
  const before = calls.find(
    (c) => c.place === place && sameness(c.asked) === same,
  );
  const call = before ?? {
    key: crypto.randomUUID(),
    place,
    asked,
    words,
    at: now,
  };
  if (now - call.at > KNOWN)
    throw new Error(
      "This call was made about a day ago, so Atom may do it a second time. See in Data whether it was done, then forget it.",
    );
  waiting.add(call.key);
  // Before it is sent: the page may be left, or loaded again, meanwhile.
  change([...calls.filter((c) => c.key !== call.key), call]);
  try {
    const made = await ask<Made>("/operations/call", {
      body: { ...asked, retry_key: call.key },
    });
    waiting.delete(call.key);
    forget(call.key);
    return made;
  } catch (e) {
    waiting.delete(call.key);
    // A refusal says nothing of the first time, when this is a call again.
    if (answered(e) && !before) forget(call.key);
    else if (answered(e)) change([...calls]);
    else {
      const why = e instanceof Error ? e.message : String(e);
      change(calls.map((c) => (c.key === call.key ? { ...c, why } : c)));
    }
    throw e;
  }
}

/** Whether `e` says that the call was not done. */
function answered(e: unknown) {
  return e instanceof ServerError && e.status < 500;
}

/** The calls of `operation` that have no answer. */
export function useCalls(place: string, operation: string) {
  const all = React.useSyncExternalStore(listen, () => calls);
  return all
    .filter((c) => c.place === place && c.asked.operation === operation)
    .map((c) => ({ ...c, waiting: waiting.has(c.key) }));
}

function listen(heard: () => void) {
  listeners.add(heard);
  return () => {
    listeners.delete(heard);
  };
}
