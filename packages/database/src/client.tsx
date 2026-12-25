"use client";

import * as React from "react";
import type { View } from "./sql";

/** A call about the database: its tables, SQL, or what someone may do with a
 * record. */
export type Call = "" | "/query" | "/access";

/** How the explorer reaches a database: Atom's `/database` and the calls
 * under it, however the app that shows it gets there. */
export type DatabaseClient = {
  /** Names the database, so that nothing kept of one is shown of another. */
  id: string;
  /** Throws a `DatabaseError` when it is refused. */
  request<T>(
    path: Call,
    init?: { body?: unknown; signal?: AbortSignal },
  ): Promise<T>;
};

export class DatabaseError extends Error {
  constructor(
    message: string,
    readonly status: number,
  ) {
    super(message);
  }
}

/** A client over HTTP: `send` puts the request to the server, with whatever
 * says who is asking. */
export function databaseOver(
  id: string,
  send: (path: Call, init: RequestInit) => Promise<Response>,
): DatabaseClient {
  return {
    id,
    async request<T>(
      path: Call,
      init: { body?: unknown; signal?: AbortSignal } = {},
    ) {
      const response = await send(path, {
        method: init.body ? "POST" : "GET",
        headers: { "content-type": "application/json" },
        body: init.body ? JSON.stringify(init.body) : undefined,
        signal: init.signal,
      });
      const answer = await response.json().catch(() => null);
      if (!response.ok) {
        throw new DatabaseError(
          answer?.error ??
            answer?.errors?.[0]?.message ??
            `The server answered ${response.status}`,
          response.status,
        );
      }
      return answer as T;
    },
  };
}

export type DatabaseContextValue = {
  client: DatabaseClient;
  /** The address of the page that shows the explorer. */
  path: string;
  /** The tenant chosen in the app around it. */
  tenant: { id: string; name: string } | null;
  /** Said to who is about to change rows, after what is so everywhere. */
  onChange?: string;
  /** The page that says who may do what with a record. */
  accessPath?: string;
};

const DatabaseContext = React.createContext<DatabaseContextValue | null>(null);

export function DatabaseProvider({
  value,
  children,
}: {
  value: DatabaseContextValue;
  children: React.ReactNode;
}) {
  return (
    <DatabaseContext.Provider value={value}>
      {children}
    </DatabaseContext.Provider>
  );
}

export function useDatabase() {
  const database = React.useContext(DatabaseContext);
  if (!database) throw new Error("wrap the explorer in a DatabaseProvider");
  return database;
}

/** The address that asks about a record, or about a model when it names none.
 * `path` may have parameters of its own. */
export function accessHref(path: string, model: string, id?: string) {
  const asked = new URLSearchParams(id ? { model, id } : { model });
  return `${path}${path.includes("?") ? "&" : "?"}${asked}`;
}

/** The address that shows a table, or only its rows with a value. */
export function tableHref(path: string, table: string, only?: View["only"]) {
  return `${path}?${new URLSearchParams({ table, ...only })}`;
}
