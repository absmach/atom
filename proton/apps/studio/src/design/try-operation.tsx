import { tableHref } from "@atom/database/client";
import { AsyncCombobox } from "@atom/ui/async-combobox";
import { Button } from "@atom/ui/button";
import { Input } from "@atom/ui/input";
import { Label } from "@atom/ui/label";
import { Link } from "@atom/ui/navigation";
import { useMutation } from "@tanstack/react-query";
import * as React from "react";
import { useRun } from "../running";
import { ask } from "../server";
import { Choice } from "./generated";
import type { Operation } from "./operations";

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
  const asked = { ...from, operation: of.name, id, typed };
  // The same call again, after one that did not answer, is done once.
  const last = React.useRef({ asked: "", key: "" });
  const call = useMutation({
    mutationFn: () => {
      const now = JSON.stringify(asked);
      if (last.current.asked !== now)
        last.current = { asked: now, key: crypto.randomUUID() };
      return ask<{ id: string }>("/operations/call", {
        body: { ...asked, retry_key: last.current.key },
      });
    },
    onSuccess: () => {
      last.current.asked = "";
    },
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
      <Pick
        {...from}
        label={of.model}
        model={of.model}
        value={id}
        onChange={setId}
      />
      {Object.entries(of.input).map(([name, t]) => {
        const value = typed[name] ?? "";
        const set = (text: string) => setTyped({ ...typed, [name]: text });
        const label = t.optional ? `${name} (optional)` : name;
        if (t.type === "Record")
          return (
            <Pick
              key={name}
              {...from}
              label={label}
              model={t.model}
              value={value}
              onChange={set}
            />
          );
        return (
          <Labelled key={name} label={label}>
            {t.type === "Enum" || t.type === "Bool" ? (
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
                inputMode={t.type === "Long" ? "numeric" : undefined}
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
        <p role="alert" className="whitespace-pre-wrap text-destructive">
          {call.error.message}
        </p>
      ) : call.data ? (
        <output className="text-emerald-700 dark:text-emerald-400">
          Done: {of.result}{" "}
          <Link
            href={tableHref("/data", of.table, {
              column: "id",
              value: call.data.id,
            })}
            className="underline"
          >
            <code>{call.data.id}</code>
          </Link>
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

const ID = /^[\da-f]{8}(-[\da-f]{4}){3}-[\da-f]{12}$/i;

/** One of the records of a model that the caller sees, or any by its id. */
function Pick({
  who,
  tenant,
  label,
  model,
  value,
  onChange,
}: {
  who: string;
  tenant: string;
  label: string;
  model: string;
  value: string;
  onChange: (id: string) => void;
}) {
  const at = React.useId();
  return (
    <div className="grid gap-1">
      <Label id={at} asChild>
        <span>{label}</span>
      </Label>
      <AsyncCombobox
        aria-labelledby={at}
        value={value}
        onChange={onChange}
        // With the database's own answers, which its news makes old.
        queryKey={["state", "records", who, tenant, model]}
        fetchPage={async ({ search }) => {
          const id = search.trim();
          if (ID.test(id))
            return { items: [{ value: id, label: id }], nextOffset: null };
          const { items } = await ask<{ items: Record<string, unknown>[] }>(
            "/operations/records",
            { body: { who, tenant, model, search } },
          );
          return {
            items: items.map((r) => ({ value: String(r.id), label: named(r) })),
            nextOffset: null,
          };
        }}
        searchPlaceholder="Find by its text, or give an id"
        emptyText={`They see no such ${model}.`}
      />
    </div>
  );
}
