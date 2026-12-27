// The app as it runs, for the pages that start it or ask about it. Apart from
// the Run page, which brings the database's with it: Studio's first script
// has this.

import { useQuery } from "@tanstack/react-query";
import { ask } from "./server";
import { useWork } from "./work";

type Person = {
  identifier: string;
  name: string;
  tenants: { id: string; name: string; roles: string[] }[];
};

/** `"starting"`, or one of these with an address or a reason. */
type Said = string | { [state: string]: string } | null;

/** A `compose.yaml` the person has not agreed to yet as it is. */
export type Offer = {
  id: string;
  /** They agreed to it before, as it was then. */
  changed: boolean;
  /** Each service, and what it is made of. */
  services: [string, string][];
  text: string;
};

/** One of the project's own services. */
export type Service = {
  name: string;
  state:
    | "running"
    | "done"
    | "starting"
    | "unhealthy"
    | "restarting"
    | { failed: number };
  /** Where it answers on this machine. */
  ports: string[];
};

export type Run = {
  on: boolean;
  /** Some version of the app answers. */
  up: boolean;
  /** The password of everyone made by the seeds. */
  password: string;
  /** Where each of the people signs in. */
  links: { app: string | null; console: string | null }[];
  heard: {
    state: Said;
    console: Said;
    web: Said;
    /** The UI is shown as it is built for production, not live. */
    built: boolean;
    /** What became of the project's `compose.yaml`. */
    compose: "taken" | { waits: Offer } | { wrong: string };
    services: Service[];
    no_services: string | null;
    people: Person[];
    seen: {
      people: [string, [string, number][]][];
      errors: string[];
      unseen: string[];
    } | null;
    database: string;
    old_seeds: boolean;
    log: string[];
  };
};

export const said = (what: Said, state: string) =>
  what && typeof what === "object" ? what[state] : undefined;

/** Whether the app runs, and what it said. */
export function useRun() {
  return useQuery({
    queryKey: ["run"],
    queryFn: ({ signal }) => ask<Run>("/run", { signal }),
  });
}

export function useStop() {
  return useWork(
    () => ask("/run", { method: "DELETE" }),
    () => "The app has stopped",
  );
}

export function useStart() {
  return useWork(
    () => ask("/run", { body: {} }),
    () => "The app is starting",
  );
}
