import { Button } from "@atom/ui/button";
import { Link } from "@atom/ui/navigation";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@atom/ui/select";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Redo2, Undo2, X } from "lucide-react";
import * as React from "react";
import { toast } from "sonner";
import { useAgents } from "../agent-context";
import { AskAgent } from "../ask-agent";
import { ask } from "../server";
import { useWork } from "../work";
import { contrast } from "./colour";
import type { Editing } from "./editing";
import { Palettes } from "./looks";
import { Field, type Variable } from "./theme-field";
import type { Ui } from "./ui";

type Theme = { file: string | null; variables: Variable[] };

/** The colours that every app's theme has by the same names: `ui/theme.rs`. */
const MAIN = {
  "--look-primary": "primary",
  "--look-accent": "accent",
  "--look-background": "background",
  "--look-text": "text",
} as const;
const NAMES = Object.keys(MAIN);
const KEY = ["ui", "theme"];

/** The theme as its file has it; `watch`, for others change that too and
 * nobody tells of it. */
export function useTheme(watch = false) {
  return useQuery({
    queryKey: KEY,
    refetchInterval: watch && 3000,
    queryFn: ({ signal }) => ask<Theme>("/ui/theme", { signal }),
  });
}

/** Whether a theme has its main colours by the names Studio knows. */
export const named = (theme: Theme) =>
  NAMES.every((n) => theme.variables.some((v) => v.name === n));

/** Beside the board: the values that the whole app is drawn with. */
export function ThemePanel({
  ui,
  of: { board, editor, state },
  onClose,
}: {
  ui: Ui;
  of: Editing;
  onClose: () => void;
}) {
  const client = useQueryClient();
  const { data, error } = useTheme(true);
  // Written here, or taken back with Ctrl+Z on the board.
  const steps = `${state?.undoable} ${state?.redoable}`;
  // biome-ignore lint/correctness/useExhaustiveDependencies: the steps say when
  React.useEffect(() => {
    client.invalidateQueries({ queryKey: KEY });
  }, [steps, client]);
  const all = data?.variables ?? [];
  const value = (name: string) => all.find((v) => v.name === name)?.value ?? "";
  const keep = (values: Record<string, string>) => {
    if (!editor) return;
    const was = Object.fromEntries(
      Object.keys(values).map((n) => [n, value(n)]),
    );
    // Shown as it will be; read again, it is as it is.
    client.setQueryData<Theme>(
      KEY,
      (t) =>
        t && {
          ...t,
          variables: t.variables.map((v) => ({
            ...v,
            value: values[v.name] ?? v.value,
          })),
        },
    );
    editor
      .theme(values, was)
      .catch((e: Error) => toast.error(e.message))
      .finally(() => client.invalidateQueries({ queryKey: KEY }));
  };
  const field = (v: Variable) => (
    <Field
      key={v.name}
      of={v}
      onTry={(value) => editor?.tryTheme({ [v.name]: value })}
      onKeep={(value) => keep({ [v.name]: value })}
    />
  );
  const known = !!data && named(data);
  const read = contrast(value("--look-text"), value("--look-background"));
  const colours = all.filter((v) => v.kind === "colour");
  // The main ones first, in their order.
  const rank = ({ name }: Variable) =>
    NAMES.includes(name) ? NAMES.indexOf(name) : NAMES.length;
  colours.sort((a, b) => rank(a) - rank(b));
  return (
    <aside
      aria-label="Theme"
      className="grid w-80 shrink-0 grid-cols-[minmax(0,1fr)] content-start gap-5 overflow-y-auto border-l bg-card p-4 text-sm"
    >
      <header className="flex items-center gap-1">
        <h2 className="grow font-semibold">Theme</h2>
        <Button
          size="icon"
          variant="ghost"
          aria-label="Undo"
          disabled={!state?.undoable}
          onClick={() => editor?.undo()}
        >
          <Undo2 />
        </Button>
        <Button
          size="icon"
          variant="ghost"
          aria-label="Redo"
          disabled={!state?.redoable}
          onClick={() => editor?.redo()}
        >
          <Redo2 />
        </Button>
        <Button
          size="icon"
          variant="ghost"
          aria-label="Close"
          onClick={onClose}
        >
          <X />
        </Button>
      </header>
      {board?.distant ? (
        <p className="text-muted-foreground">
          From this far, the screens are pictures from the last check.{" "}
          <button
            type="button"
            className="text-link underline underline-offset-2"
            onClick={() => board.zoomTo(0.4)}
          >
            Zoom in
          </button>{" "}
          to see them change.
        </p>
      ) : null}
      {error ? (
        <p role="alert" className="text-destructive">
          {error.message}
        </p>
      ) : !data ? null : (
        <>
          {known ? (
            <Palettes
              own={ui.ideas.palettes}
              all={ui.offers.palettes}
              color={value("--look-primary")}
              background={value("--look-background")}
              onPick={(p) =>
                p &&
                keep(
                  Object.fromEntries(
                    Object.entries(MAIN).map(([n, of]) => [n, p.colors[of]]),
                  ),
                )
              }
            />
          ) : (
            <div className="grid justify-items-start gap-2">
              <p className="text-muted-foreground">
                {data.file
                  ? "Palettes need the main colors by the names Studio knows. This theme has others."
                  : "This UI has no theme that can be changed by hand."}
              </p>
              <AskAgent task={{ task: "name_theme" }}>
                {data.file
                  ? "Have the agent name them"
                  : "Have the agent make one"}
              </AskAgent>
            </div>
          )}
          {read !== null && read < 4.5 ? (
            <output className="text-amber-700 dark:text-amber-400">
              The text is hard to read on the background: its contrast is{" "}
              {read.toFixed(1)}, and should be 4.5 or more.
            </output>
          ) : null}
          <Group title="Colors">{colours.map(field)}</Group>
          <Group title="Sizes and corners">
            {all.filter((v) => v.kind === "length").map(field)}
          </Group>
          <Fonts ui={ui} />
        </>
      )}
      <footer className="grid gap-1 border-t pt-4 text-muted-foreground">
        <p>For another layout, technology or other screens:</p>
        <Link
          href="/ui?view=look"
          className="text-link underline underline-offset-2"
        >
          Remake the UI
        </Link>
      </footer>
    </aside>
  );
}

function Group({
  title,
  children,
}: {
  title: string;
  children: React.ReactNode[];
}) {
  if (!children.length) return null;
  return (
    <section className="grid gap-1.5">
      <h3 className="font-medium">{title}</h3>
      {children}
    </section>
  );
}

/** The choice of no font: an item of a list cannot be empty. */
const SYSTEM = "system";

/** Fonts come with the app, so an agent puts others in. */
function Fonts({ ui }: { ui: Ui }) {
  const { request } = useAgents();
  const [picked, setPicked] = React.useState(ui.settings.font);
  const change = useWork(async (font: string) => {
    await ask("/ui", { method: "PUT", body: { font } });
    await request({ task: "set_fonts" });
  });
  return (
    <section className="grid justify-items-start gap-2">
      <h3 className="font-medium">Fonts</h3>
      <Select
        value={picked || SYSTEM}
        onValueChange={(v) => setPicked(v === SYSTEM ? "" : v)}
      >
        <SelectTrigger aria-label="Fonts" className="w-full">
          <SelectValue />
        </SelectTrigger>
        <SelectContent position="popper">
          <SelectItem value={SYSTEM}>The system's own</SelectItem>
          {ui.offers.fonts.map((f) => (
            <SelectItem key={f.label} value={f.label}>
              {f.label}: {f.heading}
              {f.body === f.heading ? "" : ` and ${f.body}`}
            </SelectItem>
          ))}
        </SelectContent>
      </Select>
      {picked !== ui.settings.font ? (
        <Button
          size="sm"
          variant="outline"
          disabled={change.isPending}
          onClick={() => change.mutate(picked)}
        >
          Have the agent put them in
        </Button>
      ) : null}
    </section>
  );
}
