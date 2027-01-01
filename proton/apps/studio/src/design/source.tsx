import { Button } from "@atom/ui/button";
import { PaneButtons } from "@atom/ui/pane";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@atom/ui/select";
import * as React from "react";
import { useEmbedded } from "../embedded";
import type { Problem, Project, Requirement } from "../project";
import { ask } from "../server";
import { useWork } from "../work";
import { place } from "./cedar";
import { CodeFile } from "./code";
import { useDrafts } from "./drafts";
import { type Code, useOperations } from "./operations";

/** A place in the sources: a file's, or the first that has it. */
export type Goal = { file: string | null; path: string };

/** The files the project is written in, to edit where they are Studio's. */
export function Source({
  project,
  problems,
  goal,
}: {
  project: Project;
  /** Of the sources, and of the types of the code. */
  problems: Problem[];
  goal: Goal | null;
}) {
  const { inputs, error } = project;
  const embedded = useEmbedded();
  const [drafts, setDraft] = useDrafts();
  const [chosen, setChosen] = React.useState<string | null>(null);
  const [asked, setAsked] = React.useState<Goal | null>(null);
  const [target, setTarget] = React.useState<Goal | null>(null);

  /** Show `to`, opening the file it is in. */
  function go(to: Goal) {
    const file = inputs.find((f) =>
      to.file ? f.name === to.file : place(f.text, to.path),
    );
    if (file) setChosen(file.name);
    setTarget({ ...to });
  }
  if (goal !== asked) {
    setAsked(goal);
    if (goal) go(goal);
  }

  const file = inputs.find((f) => f.name === chosen) ?? inputs[0];
  const draft = file ? drafts[file.name] : undefined;
  const text = draft?.text ?? file?.text ?? "";
  // Written only while the file says what Studio last read: what changed it
  // meanwhile is not lost, and shows here before it can be replaced.
  const save = useWork(
    (of: { name: string; text: string; was: string }) =>
      ask("/files", { method: "PUT", body: of }),
    () => "Saved",
  );
  const [models, names] = React.useMemo(() => {
    const all = Object.values(project.schema?.models ?? {});
    const models = all.map((m) => m.name);
    const fields = all.flatMap((m) => Object.keys(m.fields));
    const roles = project.schema?.roles ?? [];
    return [models, [...new Set([...models, ...fields, ...roles])]];
  }, [project.schema]);
  const here = React.useMemo(
    () => problems.filter((p) => !p.file || p.file === file?.name),
    [problems, file?.name],
  );

  if (!file) return <p className="p-4 text-sm">There are no sources yet.</p>;
  const readOnly = embedded || file.generated;
  // Saved, or typed back to what it was.
  if (draft && draft.text === file.text) setDraft(file.name, null);
  const moved = draft && draft.base !== file.text;

  return (
    <div className="flex min-h-0 grow flex-col">
      <div className="flex items-center gap-2 border-b px-2 py-1.5">
        <Select value={file.name} onValueChange={setChosen}>
          <SelectTrigger size="sm" aria-label="File" className="min-w-0">
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            {inputs.map((f) => (
              <SelectItem key={f.name} value={f.name}>
                {f.label}
                {drafts[f.name] ? " · not saved" : ""}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
        {readOnly ? (
          <span className="ml-auto text-xs text-muted-foreground">
            {embedded ? "Read only" : "Written from your models"}
          </span>
        ) : (
          <Button
            size="sm"
            className="ml-auto"
            title="Ctrl+S"
            disabled={!draft || save.isPending}
            onClick={() =>
              save.mutate({ name: file.name, text, was: file.text })
            }
          >
            Save
          </Button>
        )}
        <PaneButtons />
      </div>
      {moved ? (
        <div
          role="alert"
          className="flex flex-wrap items-center gap-2 border-b bg-muted px-3 py-2 text-sm"
        >
          The file changed meanwhile. Saving replaces what it says now.
          <Button
            size="sm"
            variant="outline"
            onClick={() => setDraft(file.name, null)}
          >
            Drop my changes
          </Button>
        </div>
      ) : null}
      <div className="min-h-0 grow">
        <CodeFile
          key={file.name}
          name={file.name}
          text={text}
          names={names}
          models={models}
          problems={here}
          goal={target}
          readOnly={readOnly}
          onChange={(now) =>
            setDraft(file.name, {
              base: draft?.base ?? file.text,
              text: now,
            })
          }
          onSave={(now) => {
            if (now !== file.text && !readOnly)
              save.mutate({ name: file.name, text: now, was: file.text });
          }}
        />
      </div>
      <section
        aria-label="Problems"
        className="max-h-56 shrink-0 overflow-y-auto border-t text-sm"
      >
        {error ? <p className="px-3 py-2 text-destructive">{error}</p> : null}
        {problems.length === 0 && !error ? (
          <p className="px-3 py-2 text-emerald-700 dark:text-emerald-400">
            No problems
          </p>
        ) : null}
        <ul className="divide-y">
          {problems.map((p, i) => (
            // biome-ignore lint/suspicious/noArrayIndexKey: two may be the same
            <li key={i}>
              <ProblemLine
                problem={p}
                onOpen={() => go({ file: p.file, path: p.path ?? "" })}
              />
              {p.file?.startsWith("operations/") &&
              !embedded &&
              !inputs.some((f) => f.name === p.file) ? (
                <Start file={p.file} onStarted={setChosen} />
              ) : null}
            </li>
          ))}
        </ul>
        <Production missing={project.production ?? []} />
      </section>
    </div>
  );
}

/**
 * What Atom in production refuses the app for. A run lets it pass, so it is
 * no problem yet: `atom deploy` refuses it, unless the optional ones are
 * left out by name.
 */
export function Production({ missing }: { missing: Requirement[] }) {
  if (missing.length === 0) return null;
  const optional = [
    ...new Set(missing.flatMap((r) => (r.feature ? [r.feature] : []))),
  ];
  return (
    <div className="border-t px-3 py-2">
      <p className="text-amber-700 dark:text-amber-400">
        Atom in production refuses this app until it declares{" "}
        {missing.length === 1 ? "this" : `these ${missing.length}`}:
      </p>
      <ul className="mt-1 grid gap-0.5">
        {missing.map((r) => (
          <li key={`${r.model}:${r.action}`}>
            <code>
              {r.model}:{r.action}
            </code>{" "}
            <span className="text-muted-foreground">
              {r.guards}
              {r.feature ? ` (optional: ${r.feature})` : ""}
            </span>
          </li>
        ))}
      </ul>
      <p className="mt-1 text-muted-foreground">
        A run lets them pass.
        {optional.length > 0
          ? ` What is optional can be left out on purpose: atom deploy --without ${optional.join(",")}.`
          : ""}
      </p>
    </div>
  );
}

/** A script that `proton.toml` names and is not there: with what it has to
 * export, to go on from. */
export function script(file: string, { operations, hooks }: Code) {
  const all = [
    ...operations.map((o) => ({
      ...o,
      type: o.outside ? "AppFunction" : "Operation",
    })),
    ...hooks.map((h) => ({ ...h, type: "Hook" })),
  ];
  const of = all.flatMap(({ name, type, handler }) =>
    "script" in handler && handler.script.file === file
      ? [{ as: handler.script.export, name, type }]
      : [],
  );
  const types = [...new Set(of.map((o) => o.type))].sort();
  const typed = file.endsWith(".ts");
  const up = "../".repeat(file.split("/").length - 2) || "./";
  return [
    ...(typed && of.length > 0
      ? [`import type { ${types.join(", ")} } from "${up}atom"\n`]
      : []),
    ...of.map(
      ({ as, name, type }) =>
        `export const ${as}${typed ? `: ${type}<"${name}">` : ""} = async ({ fail }) => {\n  return fail("not written yet")\n}\n`,
    ),
  ].join("\n");
}

function Start({
  file,
  onStarted,
}: {
  file: string;
  onStarted: (file: string) => void;
}) {
  const { data } = useOperations();
  const start = useWork(
    (text: string) =>
      ask("/files", { method: "PUT", body: { name: file, text } }),
    () => {
      onStarted(file);
      return `${file} is there`;
    },
  );
  if (!data) return null;
  return (
    <Button
      size="sm"
      variant="outline"
      className="mx-3 mb-2"
      disabled={start.isPending}
      onClick={() => start.mutate(script(file, data))}
    >
      Start the file
    </Button>
  );
}

function ProblemLine({
  problem: p,
  onOpen,
}: {
  problem: Problem;
  onOpen: () => void;
}) {
  return (
    <button
      type="button"
      className="grid w-full gap-0.5 px-3 py-2 text-left hover:bg-muted"
      onClick={onOpen}
    >
      <span>
        <code className="text-destructive">{p.code}</code> {p.message}
      </span>
      {p.help ? <span className="text-muted-foreground">{p.help}</span> : null}
      <span className="text-xs text-muted-foreground">
        {[p.file, p.path].filter(Boolean).join(" · ")}
      </span>
    </button>
  );
}
