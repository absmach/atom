import { Button } from "@atom/ui/button";
import { cn } from "@atom/ui/cn";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@atom/ui/select";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { History, Play, Plus, X } from "lucide-react";
import * as React from "react";
import { toast } from "sonner";
import { useAgents } from "./agent-context";
import { Chat } from "./chat";
import { Dock } from "./dock";
import { ask } from "./server";
import { atWork, bareTitle, TerminalView } from "./terminal";

/** The agents at work on the project. */
export function AgentPane() {
  const { way, setWay } = useAgents();
  return (
    <Dock name="agents" label="Agents" width={560}>
      <div className="flex h-10 shrink-0 items-center gap-1 border-b px-2">
        {(
          [
            ["chat", "Conversation"],
            ["terminal", "Terminals"],
          ] as const
        ).map(([to, label]) => (
          <Button
            key={to}
            size="sm"
            variant="ghost"
            aria-pressed={way === to}
            className="aria-pressed:bg-tint aria-pressed:text-link"
            onClick={() => setWay(to)}
          >
            {label}
          </Button>
        ))}
      </div>
      {way === "chat" ? <Chat /> : <Terminals />}
    </Dock>
  );
}

/** Each agent in a terminal of its own. */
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

  if (!data) return null;
  const choosing = starting || !current;
  return (
    <>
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
          <TerminalView
            id={t.id}
            shown={!choosing && t === current}
            onTitle={(title) => setTitles((all) => ({ ...all, [t.id]: title }))}
          />
        </div>
      ))}
    </>
  );
}
