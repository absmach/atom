/** The compiled model, as Proton gives it, and what the graph says of it. */

export type FieldType =
  | { kind: "scalar"; scalar: string }
  | { kind: "enum"; values: string[]; name?: string }
  | { kind: "ref"; target: string }
  | { kind: "principal_ref" }
  | { kind: "many"; target: string; through: string }
  | { kind: "roles" };

export type Field = {
  name: string;
  ty: FieldType;
  optional: boolean;
  unique: boolean;
  implicit: boolean;
};

type Rule = { allow_src: string | null; deny_src: string | null };

export type Model = {
  name: string;
  table: string;
  scope: { kind: "global" | "tenant_root" | "tenant"; field?: string };
  fields: Record<string, Field>;
  indexes: string[][];
  access: {
    actions: Record<string, Rule>;
    fields: Record<string, Record<string, Rule>>;
    custom: Record<string, Rule>;
  };
  skip: Record<string, string>;
};

export type Models = Record<string, Model>;

export type Node = {
  name: string;
  x: number;
  y: number;
  h: number;
  tone: "root" | "scoped" | "global";
  made: "project" | "built_in" | "generated";
  principal: boolean;
  rules: number;
  origin: string;
  fields: { name: string; ty: string; implicit: boolean }[];
};

export type Edge = {
  from: number;
  to: number;
  row: number;
  label: string;
  implicit: boolean;
};

export type Layout = { nodes: Node[]; edges: Edge[] };

export type Design = {
  layout: Layout;
  tenant: string | null;
  roles: string[];
  role_includes: Record<string, string[]>;
  models: Models;
  types: string[];
  declared: Record<
    string,
    {
      fields: Record<string, string>;
      deletable: boolean;
      /** The declaration as written: a change is made only over it. */
      source: string | null;
    }
  >;
};

export function typeText(ty: FieldType): string {
  switch (ty.kind) {
    case "scalar":
      return ty.scalar;
    case "enum":
      return ty.values.join(" | ");
    case "ref":
      return ty.target;
    case "principal_ref":
      return "principal";
    case "many":
      return `${ty.target}[]`;
    case "roles":
      return "roles";
  }
}

/** The models `text` names, best first: by their own name (the same, then
 * starting with it, then holding it), then by a field's. */
export function found(models: Models, text: string): string[] {
  const sought = text.trim().toLowerCase();
  if (!sought) return [];
  const rank = (m: Model) => {
    const name = m.name.toLowerCase();
    const fields = Object.keys(m.fields).map((f) => f.toLowerCase());
    if (name === sought) return 0;
    if (name.startsWith(sought)) return 1;
    if (name.includes(sought)) return 2;
    if (fields.includes(sought)) return 3;
    return fields.some((f) => f.includes(sought)) ? 4 : null;
  };
  return Object.values(models)
    .flatMap((m) => {
      const r = rank(m);
      return r === null ? [] : [{ r, name: m.name }];
    })
    .sort((a, b) => a.r - b.r || a.name.localeCompare(b.name))
    .map((m) => m.name);
}

export type Link = { label: string; to: string };

/** A model's references, and the references to it. */
export function links(models: Models, m: Model) {
  const tenant = (f: Field) => (f.implicit ? " (tenant)" : "");
  const out = Object.values(m.fields).flatMap((f): Link[] => {
    if (f.ty.kind === "ref") {
      const label = `${f.name} → ${f.ty.target}${f.optional ? "?" : ""}${tenant(f)}`;
      return [{ label, to: f.ty.target }];
    }
    if (f.ty.kind === "many") {
      const label = `${f.name} → ${f.ty.target}[] via ${f.ty.through}`;
      return [{ label, to: f.ty.target }];
    }
    return [];
  });
  const into = Object.values(models).flatMap((o) =>
    Object.values(o.fields).flatMap((f): Link[] => {
      if (!("target" in f.ty) || f.ty.target !== m.name) return [];
      const many = f.ty.kind === "many" ? "[]" : "";
      return [{ label: `${o.name}.${f.name}${many}${tenant(f)}`, to: o.name }];
    }),
  );
  return { out, into };
}

/** Every rule of a model, as it was written. */
export function rules(m: Model) {
  const all: { what: string; allow: boolean; source: string }[] = [];
  const add = (what: string, r: Rule) => {
    if (r.allow_src) all.push({ what, allow: true, source: r.allow_src });
    if (r.deny_src) all.push({ what, allow: false, source: r.deny_src });
  };
  for (const [action, r] of Object.entries(m.access.actions)) add(action, r);
  for (const [action, r] of Object.entries(m.access.custom)) add(action, r);
  for (const [field, of] of Object.entries(m.access.fields))
    for (const [action, r] of Object.entries(of)) add(`${action} .${field}`, r);
  return all;
}
