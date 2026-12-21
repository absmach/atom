import { Button } from "@atom/ui/button";
import { X } from "lucide-react";
import type * as React from "react";
import {
  type Design,
  type Link,
  links,
  type Model,
  rules,
  typeText,
} from "./model";

/** A panel over the graph, at its right. */
export function Card({
  title,
  about,
  onClose,
  children,
}: {
  title: string;
  about: string;
  onClose?: () => void;
  children: React.ReactNode;
}) {
  return (
    <section
      aria-label={title}
      className="absolute top-2 right-2 grid max-h-[calc(100%-1rem)] w-96 max-w-[calc(100%-1rem)] gap-4 overflow-y-auto rounded-lg border bg-popover p-4 text-sm shadow-lg"
    >
      <header className="flex items-start justify-between gap-2">
        <div>
          <h2 className="text-base font-semibold">{title}</h2>
          <p className="text-muted-foreground">{about}</p>
        </div>
        {onClose ? (
          <Button
            size="icon-sm"
            variant="ghost"
            aria-label="Close"
            onClick={onClose}
          >
            <X />
          </Button>
        ) : null}
      </header>
      {children}
    </section>
  );
}

export function Part({
  title,
  children,
}: {
  title: string;
  children: React.ReactNode;
}) {
  return (
    <section className="grid gap-1.5">
      <h3 className="font-semibold">{title}</h3>
      {children}
    </section>
  );
}

const SCOPES = {
  global: () => "in no tenant",
  tenant_root: () => "the tenant",
  tenant: (m: Model) => `in the tenant of its ${m.scope.field}`,
};

/** One model: its fields, what it refers to, and its rules. */
export function ModelCard({
  design,
  model: m,
  onSelect,
}: {
  design: Design;
  model: Model;
  onSelect: (name: string | null) => void;
}) {
  const { out, into } = links(design.models, m);
  const all = rules(m);
  return (
    <Card
      title={m.name}
      about={`Table ${m.table}, ${SCOPES[m.scope.kind](m)}`}
      onClose={() => onSelect(null)}
    >
      <Part title="Fields">
        <ul className="grid gap-1 font-mono text-xs">
          {Object.values(m.fields).map((f) => (
            <li key={f.name} className="flex justify-between gap-3">
              <span className={f.implicit ? "opacity-60" : undefined}>
                {f.name}
              </span>
              <span className="min-w-0 truncate text-muted-foreground">
                {typeText(f.ty)}
                {f.optional ? "?" : ""}
                {f.unique ? " unique" : ""}
              </span>
            </li>
          ))}
        </ul>
      </Part>
      <Links title="Refers to" links={out} onSelect={onSelect} />
      <Links title="Referred to by" links={into} onSelect={onSelect} />
      <Part title="Rules">
        {all.length === 0 ? (
          <p className="text-muted-foreground">
            None, so every action is denied.
          </p>
        ) : (
          <ul className="divide-y">
            {all.map((r) => (
              <li key={`${r.what} ${r.allow}`} className="grid gap-1 py-1.5">
                <span className="flex gap-2 text-xs">
                  <code>{r.what}</code>
                  <span
                    className={
                      r.allow
                        ? "text-emerald-700 dark:text-emerald-400"
                        : "text-destructive"
                    }
                  >
                    {r.allow ? "allowed when" : "denied when"}
                  </span>
                </span>
                <code className="text-xs break-words whitespace-pre-wrap">
                  {r.source}
                </code>
              </li>
            ))}
          </ul>
        )}
      </Part>
      {Object.keys(m.skip).length > 0 ? (
        <Part title="Properties not proved">
          {Object.entries(m.skip).map(([property, why]) => (
            <p key={property}>
              <code>{property}</code>: {why}
            </p>
          ))}
        </Part>
      ) : null}
    </Card>
  );
}

function Links({
  title,
  links,
  onSelect,
}: {
  title: string;
  links: Link[];
  onSelect: (name: string) => void;
}) {
  if (links.length === 0) return null;
  return (
    <Part title={title}>
      <ul>
        {links.map((l) => (
          <li key={l.label}>
            <button
              type="button"
              className="w-full rounded px-1 py-0.5 text-left font-mono text-xs hover:bg-muted"
              onClick={() => onSelect(l.to)}
            >
              {l.label}
            </button>
          </li>
        ))}
      </ul>
    </Part>
  );
}
