import { useQuery, useQueryClient } from "@tanstack/react-query";
import * as React from "react";
import type { Models } from "./design/model";
import { ask, listen, type News } from "./server";

export type Problem = {
  code: string;
  message: string;
  file: string | null;
  path: string | null;
  help: string | null;
};

/** A file the project is written in. */
export type Input = { name: string; label: string; text: string };

export type Project = {
  dir: string;
  name: string;
  version: number;
  error: string | null;
  empty: boolean;
  database: "sqlite" | "postgres";
  runtime: string | null;
  diagnostics: Problem[] | null;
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
const OLD: Record<News["what"], string[]> = {
  project: [
    "project",
    "design",
    "database",
    "database-query",
    "state",
    "data",
    "rules",
  ],
  screens: ["project"],
  database: [
    "database",
    "database-query",
    "database-incoming",
    "database-facts",
    "state",
  ],
  run: ["run"],
  terminals: ["terminals"],
  all: [
    "project",
    "design",
    "projects",
    "database",
    "database-query",
    "state",
    "data",
    "rules",
    "run",
    "terminals",
  ],
};

/** Keep the page in step with the project, wherever it is changed. */
export function useNews() {
  const client = useQueryClient();
  const [connected, setConnected] = React.useState(true);
  React.useEffect(() => {
    const stop = new AbortController();
    listen(
      (news) => {
        for (const key of OLD[news.what])
          client.invalidateQueries({ queryKey: [key] });
      },
      setConnected,
      stop.signal,
    );
    return () => stop.abort();
  }, [client]);
  return connected;
}
