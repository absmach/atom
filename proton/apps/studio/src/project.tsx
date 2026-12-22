import { useQuery, useQueryClient } from "@tanstack/react-query";
import * as React from "react";
import type { Models } from "./design/model";
import { hear } from "./news";
import { ask, listen, type News } from "./server";

export type Problem = {
  code: string;
  message: string;
  file: string | null;
  path: string | null;
  help: string | null;
};

/** Something Atom in production refuses the app for, which a run lets pass. */
export type Requirement = {
  model: string;
  action: string;
  guards: string;
  /** The optional feature it is part of, which a deploy may leave out. */
  feature: string | null;
};

/** A file the project is written in. */
export type Input = { name: string; label: string; text: string };

export type Project = {
  dir: string;
  name: string;
  version: number;
  error: string | null;
  empty: boolean;
  skips_ui: boolean;
  database: "sqlite" | "postgres";
  runtime: string | null;
  diagnostics: Problem[] | null;
  production: Requirement[] | null;
  schema: {
    models: Models;
    roles: string[];
    cedar: { schema: string; policies: string };
  } | null;
  inputs: Input[];
};

export function useProject() {
  return useQuery({
    queryKey: ["project"],
    queryFn: ({ signal }) => ask<Project>("/project", { signal }),
  });
}

/** What of the page each piece of news makes old. */
const OLD: Record<Exclude<News["what"], "all">, string[]> = {
  // Not the database's tables or rows: a project that names another
  // database is told as database news too.
  project: ["project", "design", "state", "data", "rules", "ui", "next"],
  screens: ["project", "ui", "next"],
  notes: ["notes"],
  database: [
    "database",
    "database-query",
    "database-incoming",
    "database-facts",
    "state",
    "next",
  ],
  run: ["run"],
  terminals: ["terminals"],
  // Its events are taken in one by one.
  agent: [],
};
/**
 * The database's answers that the access rules shape, which project news
 * makes old though the tables stay: what a caller may do, and rows, counts
 * and records that refer to one, seen as a caller.
 */
const SEEN = ["database-query", "database-seen", "database-incoming"];

export function ruled(key: readonly unknown[]) {
  if (!SEEN.includes(key[0] as string)) return false;
  const seen = key[3];
  return (
    key[2] === "access" ||
    (typeof seen === "object" && seen !== null && "as" in seen)
  );
}

/** The steps of a run that change what is next; its log does not. */
const STATE = ["starting", "running", "kept", "failed"];

function saysState(more: unknown) {
  // None says that it ended.
  if (more === null) return true;
  const name = typeof more === "string" ? more : Object.keys(more as object)[0];
  return STATE.includes(name);
}

/** The steps of a run that change whether its screens can show. */
const UI = ["ui_starting", "ui", "canvas", "no_ui", "failed"];

function saysUi(more: unknown) {
  if (more === null) return true;
  const name = typeof more === "string" ? more : Object.keys(more as object)[0];
  return UI.includes(name);
}

/** Keep the page in step with the project, wherever it is changed. */
export function useNews() {
  const client = useQueryClient();
  const [connected, setConnected] = React.useState(true);
  React.useEffect(() => {
    const stop = new AbortController();
    listen(
      (news) => {
        if (news.what === "all") {
          client.invalidateQueries({
            predicate: (q) => q.queryKey[0] !== "drafts",
          });
          return;
        }
        if (news.what === "agent") {
          hear(client, news.more as Parameters<typeof hear>[1]);
          // A turn that ends, is undone or accepted may have done notes.
          const said = news.more as { event?: { event?: string } } | null;
          if (!said || said.event?.event === "end")
            client.invalidateQueries({ queryKey: ["notes"] });
          return;
        }
        for (const key of OLD[news.what])
          client.invalidateQueries({ queryKey: [key] });
        if (news.what === "project")
          client.invalidateQueries({ predicate: (q) => ruled(q.queryKey) });
        if (news.what === "run" && saysState(news.more))
          client.invalidateQueries({ queryKey: ["next"] });
        // The canvas comes with the app's UI, and goes with it.
        if (news.what === "run" && saysUi(news.more))
          client.invalidateQueries({ queryKey: ["ui", "canvas"] });
      },
      setConnected,
      stop.signal,
    );
    return () => stop.abort();
  }, [client]);
  return connected;
}
