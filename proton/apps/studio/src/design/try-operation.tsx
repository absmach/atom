import { tableHref } from "@atom/database/client";
import { AsyncCombobox } from "@atom/ui/async-combobox";
import { Button } from "@atom/ui/button";
import { Input } from "@atom/ui/input";
import { Label } from "@atom/ui/label";
import { Link } from "@atom/ui/navigation";
import { useMutation } from "@tanstack/react-query";
import * as React from "react";
import { useProject } from "../project";
import { useRun } from "../running";
import { ask } from "../server";
import { type Asked, forget, make, placeOf, sameness, useCalls } from "./calls";
import { Choice } from "./generated";
import type { Operation } from "./operations";

/** A call on the app as it runs, as one of its people. */
export function Try({ of }: { of: Operation }) {
  const { data: run } = useRun();
  const place = placeOf(useProject().data);
  const open = useCalls(place, of.name);
  const [as, setAs] = React.useState("0 0");
  const [id, setId] = React.useState("");
  /** How the records chosen are called, by their ids. */
  const [names, setNames] = React.useState<Record<string, string>>({});
  const [typed, setTyped] = React.useState<Record<string, string>>({});
  const callers = (run?.heard.people ?? []).flatMap((p, i) =>
    p.tenants.map((t, j) => ({ key: `${i} ${j}`, p, t })),
  );
  const caller = callers.find((c) => c.key === as) ?? callers[0];
  const from = { who: caller?.p.identifier ?? "", tenant: caller?.t.id ?? "" };
  const asked = { ...from, operation: of.name, id, typed };
  const words = [
    caller && `${caller.p.name} in ${caller.t.name}`,
    names[id] ?? id,
    ...Object.entries(typed)
      .filter(([, v]) => v)
      .map(([k, v]) => `${k} ${names[v] ?? v}`),
  ].join(", ");
  const call = useMutation({
    mutationFn: (c: { asked: Asked; words: string }) =>
      make(place, c.asked, c.words),
  });
  // What came of a call is not said of another, nor when it comes late.
  const now = sameness(asked);
  const again = open.find((c) => sameness(c.asked) === now);
  const { reset } = call;
  // biome-ignore lint/correctness/useExhaustiveDependencies: for each change of what is asked
  React.useLayoutEffect(reset, [now, reset]);
  if (!run?.up)
    return (
      <p className="border-t pt-3">
        <Link href="/run" className="text-link hover:underline">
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
        call.mutate({ asked, words });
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
        onChange={(id, name) => {
          setNames({ ...names, [id]: name });
          setId(id);
        }}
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
              onChange={(id, name) => {
                setNames({ ...names, [id]: name });
                set(id);
              }}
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
        <Button
          size="sm"
          type="submit"
          disabled={!id || call.isPending || again?.waiting}
        >
          Call {of.name}
        </Button>
        <span className="text-muted-foreground">What it writes stays.</span>
      </div>
      {open.length > 0 ? (
        <section
          aria-label="Calls without an answer"
          className="grid gap-3 border-l-2 border-amber-500 pl-3"
        >
          {open.map((c) => (
            <div key={c.key} className="grid justify-items-start gap-1.5">
              <p className="font-medium">{c.words}</p>
              {c.waiting ? (
                <p className="text-muted-foreground">Waiting for the answer…</p>
              ) : (
                <>
                  <p className="whitespace-pre-wrap">
                    {c.why ?? "No answer came, so it may have been done"}.
                    Called again from here, it is done once.
                  </p>
                  <div className="flex gap-2">
                    <Button
                      size="sm"
                      variant="outline"
                      disabled={call.isPending}
                      onClick={() => call.mutate(c)}
                    >
                      Call it again
                    </Button>
                    <Button
                      size="sm"
                      variant="ghost"
                      onClick={() => forget(c.key)}
                    >
                      Forget it
                    </Button>
                  </div>
                </>
              )}
            </div>
          ))}
        </section>
      ) : null}
      {/* One without an answer is said above. */}
      {call.isPending ||
      open.some((c) => c.why === call.error?.message) ? null : call.error ? (
        <p role="alert" className="whitespace-pre-wrap text-destructive">
          {call.error.message}
        </p>
      ) : call.data ? (
        <output className="text-emerald-700 dark:text-emerald-400">
          Done for {call.variables.words}:{" "}
          <Result of={of} result={call.data.result} />
        </output>
      ) : null}
    </form>
  );
}

/** What a call answered with, its records to open. */
function Result({ of, result }: { of: Operation; result: unknown }) {
  const shown = (model: string | undefined, value: unknown) =>
    model && typeof value === "string" ? (
      <>
        {model}{" "}
        <Link
          href={tableHref("/data", of.tables[model], { column: "id", value })}
          className="underline"
        >
          <code>{value}</code>
        </Link>
      </>
    ) : (
      <code>{value == null ? "none" : String(value)}</code>
    );
  const model = (t: { type: string; model?: string }) =>
    t.type === "Record" ? t.model : undefined;
  if (of.result.type !== "Fields") return shown(model(of.result), result);
  const values = (result ?? {}) as Record<string, unknown>;
  return Object.entries(of.result.fields).map(([name, t], n) => (
    <React.Fragment key={name}>
      {n > 0 ? ", " : null}
      {name}: {shown(model(t), values[name])}
    </React.Fragment>
  ));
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
  onChange: (id: string, name: string) => void;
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
        onChange={(id, option) => onChange(id, option.label)}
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
