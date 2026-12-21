import { Button } from "@atom/ui/button";
import { cn } from "@atom/ui/cn";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@atom/ui/select";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { History, Play, Plus, X } from "lucide-react";
import * as React from "react";
import { toast } from "sonner";
import { ask } from "./server";
import { atWork, bareTitle, TerminalView } from "./terminal";

type Terminals = {
  agents: { kind: string; label: string; installed: boolean }[];
  open: { id: number; kind: string }[];
};

const KIND = "proton-agent";
const WIDTH = "proton-agents-width";

/** The agents at work on the project, each in a terminal of its own. */
export function AgentPane() {
  const client = useQueryClient();
  const { data } = useQuery({
    queryKey: ["terminals"],
    queryFn: ({ signal }) => ask<Terminals>("/terminals", { signal }),
  });
  const [kind, setKind] = React.useState(() => localStorage.getItem(KIND));
  const [shown, setShown] = React.useState<number | null>(null);
  const [starting, setStarting] = React.useState(false);
  const [titles, setTitles] = React.useState<Record<number, string>>({});

  const agents = data?.agents.filter((a) => a.installed) ?? [];
  const chosen = agents.find((a) => a.kind === kind) ?? agents[0];
  const open = data?.open ?? [];
  const current = open.find((t) => t.id === shown) ?? open.at(-1);

  const start = useMutation({
    mutationFn: (again: boolean) =>
      ask<{ id: number }>("/terminals", {
        body: { kind: chosen?.kind, continue: again, size: [100, 30] },
      }),
    onSuccess: async ({ id }) => {
      await client.invalidateQueries({ queryKey: ["terminals"] });
      setShown(id);
      setStarting(false);
    },
    onError: (e) => toast.error(e.message),
  });
  const stop = useMutation({
    mutationFn: (id: number) => ask(`/terminals/${id}`, { method: "DELETE" }),
    onError: (e) => toast.error(e.message),
  });

  if (!data) return null;
  const choosing = starting || !current;
  return (
    <Dock>
      {open.length > 0 ? (
        <div className="flex h-10 shrink-0 items-center gap-1 overflow-x-auto border-b px-2">
          {open.map((t) => {
            const title = titles[t.id] ?? "";
            const label = data.agents.find((a) => a.kind === t.kind)?.label;
            const on = !choosing && t === current;
            return (
              <span
                key={t.id}
                className={cn(
                  "flex max-w-56 items-center rounded-md text-sm",
                  on ? "bg-tint text-link" : "hover:bg-muted",
                )}
              >
                <button
                  type="button"
                  aria-pressed={on}
                  className="flex min-w-0 items-center gap-1.5 py-1 pl-2"
                  onClick={() => {
                    setShown(t.id);
                    setStarting(false);
                  }}
                >
                  {atWork(title) ? (
                    <span
                      role="img"
                      aria-label="At work"
                      className="size-2 shrink-0 animate-pulse rounded-full bg-amber-500"
                    />
                  ) : null}
                  <span className="truncate">{bareTitle(title) || label}</span>
                </button>
                <Button
                  size="icon-xs"
                  variant="ghost"
                  aria-label={`Stop ${label}`}
                  onClick={() => stop.mutate(t.id)}
                >
                  <X />
                </Button>
              </span>
            );
          })}
          <Button
            size="icon-xs"
            variant="ghost"
            aria-label="Start another agent"
            onClick={() => setStarting(true)}
          >
            <Plus />
          </Button>
        </div>
      ) : null}
      {choosing ? (
        <div className="grid gap-3 p-4">
          <h2 className="font-semibold">Start an agent</h2>
          <p className="text-sm text-muted-foreground">
            It works in the project's folder, with Proton's tools for this run
            only. Its own settings stay as they are.
          </p>
          {chosen ? (
            <>
              <Select
                value={chosen.kind}
                onValueChange={(k) => {
                  localStorage.setItem(KIND, k);
                  setKind(k);
                }}
              >
                <SelectTrigger aria-label="Agent" className="w-full">
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  {agents.map((a) => (
                    <SelectItem key={a.kind} value={a.kind}>
                      {a.label}
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
              <div className="flex gap-2">
                <Button
                  disabled={start.isPending}
                  onClick={() => start.mutate(false)}
                >
                  <Play /> Start
                </Button>
                <Button
                  variant="outline"
                  disabled={start.isPending}
                  onClick={() => start.mutate(true)}
                >
                  <History /> Continue the last conversation
                </Button>
              </div>
            </>
          ) : (
            <p className="text-sm">
              None is installed. Studio knows{" "}
              {data.agents.map((a) => a.label).join(", ")}.
            </p>
          )}
        </div>
      ) : null}
      {open.map((t) => (
        <div
          key={t.id}
          className={cn(
            "min-h-0 grow",
            (choosing || t !== current) && "hidden",
          )}
        >
          <TerminalView
            id={t.id}
            shown={!choosing && t === current}
            onTitle={(title) => setTitles((all) => ({ ...all, [t.id]: title }))}
          />
        </div>
      ))}
    </Dock>
  );
}

/** A pane at the right, as wide as it was last dragged. */
function Dock({ children }: { children: React.ReactNode }) {
  const [width, setWidth] = React.useState(
    () => Number(localStorage.getItem(WIDTH)) || 560,
  );
  const fits = (w: number) =>
    Math.round(Math.min(Math.max(w, 320), innerWidth - 480));
  function resize(to: number) {
    setWidth(fits(to));
    localStorage.setItem(WIDTH, String(fits(to)));
  }
  return (
    <aside
      aria-label="Agents"
      style={{ width }}
      className="relative flex max-w-[60%] shrink-0 flex-col border-l bg-card"
    >
      {/* biome-ignore lint/a11y/useSemanticElements: a rule cannot be dragged */}
      <div
        role="separator"
        aria-orientation="vertical"
        aria-label="Width of the agents"
        aria-valuenow={width}
        tabIndex={0}
        className="absolute inset-y-0 -left-1 z-10 w-2 cursor-col-resize hover:bg-link/20 focus-visible:bg-link/30 focus-visible:outline-none"
        onPointerDown={(e) => e.currentTarget.setPointerCapture(e.pointerId)}
        onPointerMove={(e) => {
          if (e.currentTarget.hasPointerCapture(e.pointerId))
            resize(innerWidth - e.clientX);
        }}
        onKeyDown={(e) => {
          if (e.key === "ArrowLeft") resize(width + 20);
          if (e.key === "ArrowRight") resize(width - 20);
        }}
      />
      {children}
    </aside>
  );
}
