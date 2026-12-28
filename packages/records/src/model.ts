export type AppField = {
  name: string;
  /** A scalar such as `text` or `timestamp`, or `enum`, `ref`, `principal`, `roles`. */
  type: string;
  optional: boolean;
  target?: string;
  values?: string[];
  tenant: boolean;
  /** A new record needs a value for it. */
  required: boolean;
  /** The runtime sets it; a write may not. */
  kept: boolean;
  /** It counts the writes to the record; a change sends the one it read. */
  revision?: boolean;
  /** It can be filled, and then not changed. */
  once?: boolean;
  searched?: boolean;
};

/** A field that holds many records of `target`, read and changed on its own. */
export type AppSet = { name: string; target: string };

export type AppModel = {
  name: string;
  built_in: boolean;
  principal: boolean;
  /** The kind of caller its records are: `human`. */
  kind?: string;
  /** Atom's callers or tenants, made and deleted through its own API. */
  atoms_own: boolean;
  in_tenant: boolean;
  /** The grant templates that give something on a record of it. */
  grants?: string[];
  fields: AppField[];
  sets?: AppSet[];
};

export type AppRecord = Record<string, unknown> & { id: string };

export type AppModels = { tenant_model: string | null; items: AppModel[] };

/** A page of records, and how many there are in all, when that was asked. */
export type AppRecords = { items: AppRecord[]; total?: number };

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

/** The answer of `POST /app/access`: what the caller may do with a record. */
export type RecordAccess = {
  found: boolean;
  actions: { action: string; allowed: boolean }[];
  fields: { name: string; read: boolean; update: boolean }[];
};

/** A value as it is typed in a form; empty is none. */
export type Draft = Record<string, string>;

/** What a field is given: whatever JSON there is for one that holds JSON. */
export type Written = unknown;

const NUMBERS = ["int", "bigint", "money", "duration", "timestamp"];

export const isNumber = (field: AppField) => NUMBERS.includes(field.type);

/** The fields a person can give a value: the tenant is the one worked in,
 * and roles are given to members. */
export function writable(model: AppModel) {
  return model.fields.filter((f) => !f.tenant && !f.kept && f.type !== "roles");
}

/** The revision `record` was read at, where its model keeps one. */
export function revisionOf(model: AppModel, record: AppRecord) {
  const field = model.fields.find((f) => f.revision);
  const read = field ? record[field.name] : undefined;
  return typeof read === "number" ? read : undefined;
}

export function draftOf(field: AppField, record: AppRecord): string {
  const value = record[field.name];
  if (value === null || value === undefined) return "";
  if (field.type === "principal")
    return `${record[`${field.name}_kind`]}:${value}`;
  if (typeof value === "object") return JSON.stringify(value, null, 2);
  return String(value);
}

/** What to send for `text`. Throws, in words for the person, when the field
 * cannot take it. */
export function writtenOf(field: AppField, text: string): Written {
  const name = fieldLabel(field.name);
  if (text === "") {
    // A text may be empty where it may not be missing.
    if (field.type === "text" && !field.optional) return "";
    if (field.optional) return null;
    throw new Error(`${name} needs a value`);
  }
  if (field.type === "bool") return text === "true";
  if (isNumber(field)) {
    const n = Number(text);
    if (!Number.isSafeInteger(n)) throw new Error(`${name} is a whole number`);
    return n;
  }
  if (field.type === "json") {
    try {
      return JSON.parse(text);
    } catch {
      throw new Error(`${name} is not valid JSON`);
    }
  }
  return text;
}

/** The fields that `draft` gives another value than `before`. */
export function changed(fields: AppField[], before: Draft, draft: Draft) {
  return fields.filter((f) => (before[f.name] ?? "") !== (draft[f.name] ?? ""));
}
