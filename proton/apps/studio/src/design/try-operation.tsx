import { Button } from "@atom/ui/button";
import { Input } from "@atom/ui/input";
import { Label } from "@atom/ui/label";
import { Link } from "@atom/ui/navigation";
import { useMutation, useQuery } from "@tanstack/react-query";
import * as React from "react";
import { Failure } from "../access-rules";
import { useRun } from "../running";
import { ask } from "../server";
import { Choice } from "./generated";
import type { Operation } from "./operations";

/** What `/app/execute` takes, from what a person typed; an empty one that may
 * be left out is. */
export function sent(input: Operation["input"], typed: Record<string, string>) {
  const out: Record<string, unknown> = {};
  for (const [name, t] of Object.entries(input)) {
    const text = typed[name] ?? "";
    if (t.type === "Bool" && (text || !t.optional)) out[name] = text === "true";
    else if (text && t.type === "Long") out[name] = Number(text);
    else if (text || (t.type === "String" && !t.optional)) out[name] = text;
  }
  return out;
}

/** A call on the app as it runs, as one of its people. */
export function Try({ of }: { of: Operation }) {
  const { data: run } = useRun();
  const [as, setAs] = React.useState("0 0");
  const [id, setId] = React.useState("");
  const [typed, setTyped] = React.useState<Record<string, string>>({});
  const callers = (run?.heard.people ?? []).flatMap((p, i) =>
    p.tenants.map((t, j) => ({ key: `${i} ${j}`, p, t })),
  );
  const caller = callers.find((c) => c.key === as) ?? callers[0];
  const from = { who: caller?.p.identifier ?? "", tenant: caller?.t.id ?? "" };
  const call = useMutation({
    mutationFn: () =>
      ask<{ id: string }>("/operations/call", {
        body: { ...from, operation: of.name, id, input: sent(of.input, typed) },
      }),
  });
  if (!run?.up)
    return (
      <p className="border-t pt-3">
        <Link href="/app?view=run" className="text-link hover:underline">
          Run the app
        </Link>{" "}
        first: this calls it as one of its people.
      </p>
    );
  if (!caller)
    return (
      <p className="border-t pt-3">
        Nobody to call it as: the sample data has no people in a tenant.
      </p>
    );
  return (
    <form
      className="grid max-w-md animate-in gap-3 border-t pt-3 fade-in"
      onSubmit={(e) => {
        e.preventDefault();
        call.mutate();
      }}
    >
      <Labelled label="As">
        <Choice
          label="As"
          value={caller.key}
          of={callers.map(({ key, p, t }) => [
            key,
            `${p.name}, ${[t.name, ...t.roles].join(", ")}`,
          ])}
          onChange={(key) => {
            setAs(key);
            setId("");
          }}
        />
      </Labelled>
      <Labelled label={of.model}>
        <Pick {...from} model={of.model} value={id} onChange={setId} />
      </Labelled>
      {Object.entries(of.input).map(([name, t]) => {
        const value = typed[name] ?? "";
        const set = (text: string) => setTyped({ ...typed, [name]: text });
        return (
          <Labelled key={name} label={t.optional ? `${name} (optional)` : name}>
            {t.type === "Record" ? (
              <Pick {...from} model={t.model} value={value} onChange={set} />
            ) : t.type === "Enum" || t.type === "Bool" ? (
              <Choice
                label={name}
                value={value}
                of={(t.type === "Enum" ? t.values : ["true", "false"]).map(
                  (v) => [v, v],
                )}
                onChange={set}
              />
            ) : (
              <Input
                aria-label={name}
                type={t.type === "Long" ? "number" : "text"}
                step={1}
                required={t.type === "Long" && !t.optional}
                value={value}
                onChange={(e) => set(e.target.value)}
              />
            )}
          </Labelled>
        );
      })}
      <div className="flex items-center gap-3">
        <Button size="sm" type="submit" disabled={!id || call.isPending}>
          Call {of.name}
        </Button>
        <span className="text-muted-foreground">What it writes stays.</span>
      </div>
      {call.isPending ? null : call.error ? (
        <p role="alert" className="text-destructive">
          {call.error.message}
        </p>
      ) : call.data ? (
        <output className="text-emerald-700 dark:text-emerald-400">
          Done: {of.result} <code>{call.data.id}</code>
        </output>
      ) : null}
    </form>
  );
}

function Labelled({
  label,
  children,
}: {
  label: string;
  children: React.ReactNode;
}) {
  return (
    <div className="grid justify-items-start gap-1">
      <Label asChild>
        <span>{label}</span>
      </Label>
      {children}
    </div>
  );
}

/** A record: its first text, and its id where another has the same. */
export function named(item: Record<string, unknown>) {
  const text = Object.entries(item).find(
    ([k, v]) => k !== "id" && !k.endsWith("_id") && typeof v === "string" && v,
  );
  const id = String(item.id);
  return text ? `${text[1]} · ${id.slice(-4)}` : id;
}

/** One of the records of a model that the caller sees. */
function Pick({
  who,
  tenant,
  model,
  value,
  onChange,
}: {
  who: string;
  tenant: string;
  model: string;
  value: string;
  onChange: (id: string) => void;
}) {
  const { data, error } = useQuery({
    // With the database's own answers, which its news makes old.
    queryKey: ["state", "records", who, tenant, model],
    queryFn: () =>
      ask<{ items: Record<string, unknown>[] }>("/operations/records", {
        body: { who, tenant, model },
      }),
    retry: false,
  });
  if (error) return <Failure error={error} />;
  if (!data) return null;
  if (data.items.length === 0)
    return (
      <p className="text-muted-foreground">
        They see no {model} to call it on.
      </p>
    );
  return (
    <Choice
      label={model}
      value={value}
      of={data.items.map((r) => [String(r.id), named(r)])}
      onChange={onChange}
    />
  );
}
