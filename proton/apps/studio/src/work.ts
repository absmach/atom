// The project's database as Studio works on it: small, so that every tab can
// say what it needs without loading the Data tab.

import { useMutation, useQuery } from "@tanstack/react-query";
import { toast } from "sonner";
import type { Project } from "./project";
import { ask } from "./server";

export type State = {
  dialect: Project["database"];
  /** Where the database is, in a few words. */
  about: string;
  /** A connection URL, or a file. */
  address: string | null;
  /** None while there is no database. */
  state: {
    pending: string[];
    stuck: string | null;
    seeds: string[];
    old_seeds: boolean;
  } | null;
};

export const DATABASES = { sqlite: "SQLite", postgres: "PostgreSQL" };

export function useDatabaseState() {
  return useQuery({
    queryKey: ["state"],
    queryFn: ({ signal }) => ask<State>("/database/state", { signal }),
  });
}

/** Something done to the database; the server says what it made old. */
export function useWork<T = unknown, V = void>(
  work: (of: V) => Promise<T>,
  done?: (answer: T) => string,
) {
  return useMutation({
    mutationFn: work,
    onSuccess: (answer) => {
      if (done) toast.success(done(answer));
    },
    onError: (e) => toast.error(e.message),
  });
}

/** Changes that are written one after another, and what waits for them. */
export function inTurn() {
  let last: Promise<unknown> = Promise.resolve();
  return {
    add<T>(work: () => Promise<T>): Promise<T> {
      const mine = last.catch(() => {}).then(work);
      // Who asked for it hears of it.
      mine.catch(() => {});
      last = mine;
      return mine;
    },
    /** Once all are kept. It fails when the last was not, and is not in the
     * way of the next try. */
    async kept() {
      const all = last;
      last = Promise.resolve();
      await all;
    },
  };
}
export type Turn = ReturnType<typeof inTurn>;
