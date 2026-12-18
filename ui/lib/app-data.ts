export type AppField = {
  name: string;
  /** A scalar such as `text` or `timestamp`, or `enum`, `ref`, `principal`, `roles`. */
  type: string;
  optional: boolean;
  target?: string;
  values?: string[];
  tenant: boolean;
};

export type AppModel = {
  name: string;
  built_in: boolean;
  principal: boolean;
  in_tenant: boolean;
  fields: AppField[];
};

export type AppRecord = Record<string, unknown> & { id: string };

export type AppModels = { tenant_model: string | null; items: AppModel[] };

export type AppRecords = { items: AppRecord[]; total: number };

export type Cursor = { sort: string | number | boolean | null; id: string };

const MAX_COLUMNS = 7;

/** What a table has room for: the name first, without long or repeated values. */
export function tableFields(model: AppModel) {
  return model.fields
    .filter((f) => !f.tenant && f.type !== "json" && f.type !== "roles")
    .sort((a, b) => rank(a) - rank(b))
    .slice(0, MAX_COLUMNS);
}

function rank(field: AppField) {
  if (field.name === "name") return 0;
  if (field.type === "enum") return 1;
  return field.optional ? 3 : 2;
}

/** References whose record has a name to show in place of its id. */
export function namedReferences(model: AppModel, models: AppModel[]) {
  return model.fields
    .filter(
      (f) =>
        f.type === "ref" &&
        models
          .find((m) => m.name === f.target)
          ?.fields.some((t) => t.name === "name"),
    )
    .map((f) => f.name);
}

/** Newest first where records have a creation time, else by name. */
export function defaultSort(model: AppModel) {
  const created = model.fields.find(
    (f) =>
      f.type === "timestamp" && ["createdAt", "created_at"].includes(f.name),
  );
  if (created) return { field: created.name, desc: true };
  if (model.fields.some((f) => f.name === "name"))
    return { field: "name", desc: false };
  return undefined;
}

export function cursorAfter(
  record: AppRecord,
  sort: ReturnType<typeof defaultSort>,
): Cursor {
  const value = sort ? record[sort.field] : null;
  return { sort: (value ?? null) as Cursor["sort"], id: record.id };
}

/** `lineOwner` and `line_owner` as "Line owner". */
export function fieldLabel(name: string) {
  const words = name
    .replace(/([a-z0-9])([A-Z])/g, "$1 $2")
    .replaceAll("_", " ")
    .toLowerCase();
  return words.charAt(0).toUpperCase() + words.slice(1);
}

export async function appRequest<T>(
  path: "models" | "list",
  init: { body?: unknown; signal?: AbortSignal } = {},
): Promise<T> {
  const response = await fetch(`/api/app/${path}`, {
    method: init.body ? "POST" : "GET",
    headers: { "content-type": "application/json" },
    credentials: "same-origin",
    body: init.body ? JSON.stringify(init.body) : undefined,
    signal: init.signal,
  });
  const answer = await response.json().catch(() => null);
  if (!response.ok) {
    throw new Error(
      answer?.error ??
        answer?.errors?.[0]?.message ??
        `Atom answered ${response.status}`,
    );
  }
  return answer as T;
}

/** A data browser bound to one selection. The key and request always agree. */
export function appDataClient(tenantId: string | null) {
  return {
    list(
      model: string,
      options: {
        joins?: string[];
        filters?: { field: string; op: string; value: string }[];
        sort?: ReturnType<typeof defaultSort>;
        limit?: number;
        after?: Cursor;
      } = {},
    ) {
      const body = {
        ...options,
        model,
        tenant_id: tenantId ?? undefined,
        total: true,
      };
      return {
        queryKey: ["app-records", body] as const,
        queryFn: ({ signal }: { signal: AbortSignal }) =>
          appRequest<AppRecords>("list", { body, signal }),
      };
    },
  };
}
