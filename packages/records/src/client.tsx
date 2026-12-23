"use client";

import * as React from "react";
import type {
  AppRecord,
  AppRecords,
  Cursor,
  defaultSort,
  RecordAccess,
  Written,
} from "./model";

export type Caller = { id: string; name: string; kind?: string };

/** How to reach an app's records: Atom's `/app` calls, in one tenant. */
export type RecordsClient = {
  /** Whose records they are: part of the key of whatever is kept of them. */
  id: string;
  tenant: string | null;
  /** Who asks, whether or not the rules let them find themselves. */
  caller?: Caller;
  request<T>(
    path: string,
    init?: { method?: string; body?: unknown; signal?: AbortSignal },
  ): Promise<T>;
};

/** Someone else wrote the record since it was read; nothing was written. */
export class Moved extends Error {}

export function recordsOver(
  id: string,
  tenant: string | null,
  send: (path: string, init: RequestInit) => Promise<Response>,
  caller?: Caller,
): RecordsClient {
  return {
    id,
    tenant,
    caller,
    async request<T>(
      path: string,
      init: { method?: string; body?: unknown; signal?: AbortSignal } = {},
    ) {
      const response = await send(path, {
        method: init.method ?? (init.body ? "POST" : "GET"),
        headers: { "content-type": "application/json" },
        body: init.body ? JSON.stringify(init.body) : undefined,
        signal: init.signal,
      });
      const answer = await response.json().catch(() => null);
      if (response.ok) return answer as T;
      if (response.status === 409 && typeof answer?.revision === "number")
        throw new Moved(
          "Someone changed this record meanwhile. Look at it again",
        );
      throw new Error(
        response.status === 403
          ? "The app's rules do not allow it"
          : (answer?.error ?? `The server answered ${response.status}`),
      );
    },
  };
}

type ListOptions = {
  joins?: string[];
  filters?: { field: string; op: string; value?: string; values?: string[] }[];
  search?: string;
  sort?: ReturnType<typeof defaultSort>;
  limit?: number;
  after?: Cursor;
  /** Whether to count every record the list could give; on by default. */
  total?: boolean;
};

/** One page of the records of a model. The key and request always agree. */
export function listQuery(
  client: RecordsClient,
  model: string,
  options: ListOptions = {},
) {
  const body = {
    ...options,
    model,
    tenant_id: client.tenant ?? undefined,
    total: options.total ?? true,
  };
  return {
    queryKey: ["app-records", client.id, body] as const,
    queryFn: ({ signal }: { signal: AbortSignal }) =>
      client.request<AppRecords>("list", { body, signal }),
  };
}

/** The record as it is now, or null when it is gone from the caller's sight. */
export async function readRecord(
  client: RecordsClient,
  model: string,
  id: string,
  joins: string[] = [],
): Promise<AppRecord | null> {
  const filters = [{ field: "id", op: "eq", value: id }];
  const { items } = await client.request<AppRecords>("list", {
    body: {
      model,
      tenant_id: client.tenant ?? undefined,
      filters,
      joins,
      limit: 1,
    },
  });
  return items[0] ?? null;
}

/** A record on its own, kept with the lists: what makes them old makes it. */
export function recordQuery(
  client: RecordsClient,
  model: string,
  id: string,
  joins: string[],
) {
  return {
    queryKey: ["app-records", client.id, client.tenant, model, id] as const,
    queryFn: () => readRecord(client, model, id, joins),
  };
}

/** What the caller may do with a record. */
export function accessQuery(client: RecordsClient, model: string, id: string) {
  const body = { model, id, tenant_id: client.tenant ?? undefined };
  return {
    queryKey: ["app-access", client.id, body] as const,
    queryFn: ({ signal }: { signal: AbortSignal }) =>
      client.request<RecordAccess>("access", { body, signal }),
  };
}

export function writeRecord(
  client: RecordsClient,
  path: "create" | "update" | "delete",
  body: {
    model: string;
    id?: string;
    expected_revision?: number;
    values?: Record<string, Written>;
  },
) {
  return client.request<{ id: string } | null>(path, {
    body: { ...body, tenant_id: client.tenant },
  });
}

const Context = React.createContext<RecordsClient | null>(null);

export const RecordsProvider = Context.Provider;

export function useRecords() {
  const client = React.useContext(Context);
  if (!client) throw new Error("no RecordsProvider");
  return client;
}
