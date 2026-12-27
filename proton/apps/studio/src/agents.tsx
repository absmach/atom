import { Button } from "@atom/ui/button";
import { cn } from "@atom/ui/cn";
import { Pane, PaneButtons } from "@atom/ui/pane";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@atom/ui/select";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { ExternalLink, History, Play, Plus, X } from "lucide-react";
import * as React from "react";
import { toast } from "sonner";
import { useAgents } from "./agent-context";
import { poppedPath } from "./popped";
import { ask } from "./server";
import { atWork, bareTitle, TerminalView } from "./terminal";
import { Asked, Work } from "./work-pane";

/** Whether a terminal can be started from the pane. Not for now: an agent runs
 * without one, or in a terminal of the person's own. One that the server was
 * asked for still has its tab here. */
const STARTS: boolean = false;

/** The agents at work on the project: their turns, and those in terminals. */
export function AgentPane() {
  const { setPane } = useAgents();
  return (
    <Pane
      name="agents"
      label="Agents"
      side="right"
      width={560}
      least={320}
      onHide={() => setPane(false)}
    >
      <Terminals />
    </Pane>
  );
}

function Terminals() {
  const client = useQueryClient();
  const {
    terminals: data,
    installed: agents,
    chosen,
    choose,
    current,
    show: setShown,
  } = useAgents();
  const [starting, setStarting] = React.useState(false);
  const [titles, setTitles] = React.useState<Record<number, string>>({});
  const open = data?.open ?? [];
  // One that was asked for something elsewhere is what to see.
  const [last, setLast] = React.useState(current?.id);
  if (current?.id !== last) {
    setLast(current?.id);
    setStarting(false);
  }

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
  const popped = usePopped(open.map((t) => t.id));

  if (!data) return null;
  const choosing = starting;
  const turns = !starting && !current;
  return (
    <>
      <div className="@container flex h-10 shrink-0 items-center gap-1 border-b px-2">
        <div className="flex min-w-0 grow items-center gap-1 overflow-x-auto">
          {STARTS || open.length ? (
            <button
              type="button"
              aria-pressed={turns}
              className="shrink-0 rounded-md px-2 py-1 text-sm hover:bg-muted aria-pressed:bg-tint aria-pressed:text-link"
              onClick={() => {
                setShown(null);
                setStarting(false);
              }}
            >
              Work
            </button>
          ) : (
            <h2 className="px-2 text-sm font-medium">Agents</h2>
          )}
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
                  aria-label={`Pop out ${label}`}
                  title="In a window of its own"
                  onClick={() => popped.open(t.id)}
                >
                  <ExternalLink />
                </Button>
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
          {STARTS ? (
            <Button
              size="icon-xs"
              variant="ghost"
              aria-label="Start an agent in a terminal"
              title="Start an agent in a terminal"
              onClick={() => setStarting(true)}
            >
              <Plus />
            </Button>
          ) : null}
        </div>
        {turns ? <Asked /> : null}
        <PaneButtons />
      </div>
      {turns ? <Work /> : null}
      {choosing ? (
        <div className="grid gap-3 p-4">
          <h2 className="font-semibold">Start an agent in a terminal</h2>
          <p className="text-sm text-muted-foreground">
            Its own window, where you talk with it as you would in a shell. It
            has Proton's tools for this run only, and its settings stay as they
            are.
          </p>
          {chosen ? (
            <>
              <Select value={chosen.kind} onValueChange={choose}>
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
          {popped.is(t.id) ? (
            <div className="grid h-full place-content-center justify-items-center gap-3 p-4 text-sm">
              <p className="text-muted-foreground">
                It is in a window of its own.
              </p>
              <div className="flex gap-2">
                <Button size="sm" onClick={() => popped.focus(t.id)}>
                  Show the window
                </Button>
                <Button
                  size="sm"
                  variant="outline"
                  onClick={() => popped.close(t.id)}
                >
                  Show it here
                </Button>
              </div>
            </div>
          ) : (
            <TerminalView
              id={t.id}
              shown={!choosing && t === current}
              onTitle={(title) =>
                setTitles((all) => ({ ...all, [t.id]: title }))
              }
            />
          )}
        </div>
      ))}
    </>
  );
}

/**
 * The terminals in windows of their own, by id. A window closed by the
 * person brings its terminal back here; one whose terminal stopped closes.
 */
export function usePopped(open: number[]) {
  const [windows, setWindows] = React.useState<Record<number, Window>>({});
  const count = Object.keys(windows).length;
  const live = open.join(",");
  React.useEffect(() => {
    if (count === 0) return;
    const running = live.split(",");
    const check = () =>
      setWindows((all) => {
        const kept = Object.entries(all).filter(([id, w]) => {
          const gone = w.closed || !running.includes(id);
          if (gone && !w.closed) w.close();
          return !gone;
        });
        return kept.length === Object.keys(all).length
          ? all
          : Object.fromEntries(kept);
      });
    check();
    const every = setInterval(check, 500);
    return () => clearInterval(every);
  }, [count, live]);
  // Studio's own windows go with it.
  React.useEffect(() => {
    const away = () => {
      for (const w of Object.values(windows)) w.close();
    };
    window.addEventListener("pagehide", away);
    return () => window.removeEventListener("pagehide", away);
  }, [windows]);
  return {
    is: (id: number) => !!windows[id] && !windows[id].closed,
    open(id: number) {
      const w = window.open(
        poppedPath(id),
        `proton-terminal-${id}`,
        "popup,width=900,height=600",
      );
      if (!w) {
        toast.error("The browser did not open a window: allow pop-ups here");
        return;
      }
      setWindows((all) => ({ ...all, [id]: w }));
    },
    focus: (id: number) => windows[id]?.focus(),
    close(id: number) {
      windows[id]?.close();
      setWindows(({ [id]: _, ...rest }) => rest);
    },
  };
}
