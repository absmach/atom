import { Button } from "@atom/ui/button";
import { cn } from "@atom/ui/cn";
import { MarkdownText } from "@atom/ui/markdown";
import { Check, ChevronRight, Undo2 } from "lucide-react";
import { ask } from "./server";
import { StatusIcon } from "./status";
import { useWork } from "./work";

type Outcome =
  | "done"
  | "failing"
  | "failed"
  | "out_of_time"
  | "waiting"
  | "stopped";

/** What is said while an agent works, the same for every agent. */
export type TurnEvent =
  | { event: "text" | "question"; text: string }
  | { event: "tool"; id: string; name: string; about: string }
  | { event: "tool_end"; id: string; ok: boolean; output: string }
  | { event: "failure"; message: string }
  | { event: "file"; path: string; change: "added" | "changed" | "removed" }
  | { event: "checking" }
  | { event: "checked"; problems: string[]; before: number; held: string[] }
  | { event: "repair"; round: number }
  | { event: "end"; outcome: Outcome }
  | { event: "started" | "conversation" | "usage" };

export type Turn = {
  turn: {
    id: number;
    agent: string;
    prompt: string;
    conversation: string | null;
    status:
      | "running"
      | "interrupted"
      | "recovered"
      | "undone"
      | { ended: Outcome };
    held: string[];
  };
  events: TurnEvent[];
};

export type Turns = {
  /** One is at work now. */
  working: boolean;
  /** The one a person has to agree to, or undo, before another begins. */
  waiting: number | null;
  /** The oldest first. */
  turns: Turn[];
};

type Tool = { id: string; text: string; ok?: boolean };
type Step =
  | { is: "text"; text: string }
  | { is: "tools"; tools: Tool[] }
  | { is: "problems"; problems: string[] }
  | { is: "failure"; text: string };

/** What is shown of a turn: tools used one after another are one step, and
 * checks that find nothing are none. */
export function steps(events: TurnEvent[]): Step[] {
  const all: Step[] = [];
  const tools = new Map<string, Tool>();
  for (const e of events) {
    const last = all.at(-1);
    if (e.event === "text" || e.event === "question") {
      if (e.text.trim()) all.push({ is: "text", text: e.text });
    } else if (e.event === "tool") {
      const tool = { id: e.id, text: `${e.name} ${e.about}`.trim() };
      tools.set(e.id, tool);
      if (last?.is === "tools") last.tools.push(tool);
      else all.push({ is: "tools", tools: [tool] });
    } else if (e.event === "tool_end") {
      const tool = tools.get(e.id);
      if (tool) tool.ok = e.ok;
    } else if (e.event === "checked" && e.problems.length) {
      all.push({ is: "problems", problems: e.problems });
    } else if (e.event === "failure") {
      // Some agents say it as their answer too.
      if (last?.is === "text" && last.text.trim() === e.message.trim())
        all.pop();
      all.push({ is: "failure", text: e.message });
    }
  }
  return all;
}

/** What a turn at work does now. */
export function now(events: TurnEvent[]) {
  const last = events.at(-1);
  if (last?.event === "checking") return "Checking its work…";
  if (last?.event === "repair") return "Repairing what the checks found…";
  return "Working…";
}

const ENDED: Record<Outcome, ["good" | "wait" | "bad", string]> = {
  done: ["good", "Done"],
  failing: ["bad", "Some checks still fail"],
  failed: ["bad", "The agent failed"],
  out_of_time: ["bad", "It took too long"],
  waiting: ["wait", "Waits for you"],
  stopped: ["wait", "Stopped"],
};

/** One turn: what was asked, what the agent did, and how it ended. */
export function OneTurn({
  turn: { turn, events },
  last,
  waits,
}: {
  turn: Turn;
  last: boolean;
  waits: boolean;
}) {
  const { status } = turn;
  const files = new Map(
    events.flatMap((e) => (e.event === "file" ? [[e.path, e.change]] : [])),
  );
  return (
    <article className={cn("grid gap-3", status === "undone" && "opacity-60")}>
      <p className="ml-8 justify-self-end rounded-xl bg-tint px-3 py-2 text-sm whitespace-pre-wrap">
        {turn.prompt}
      </p>
      {steps(events).map((s, i) => (
        // biome-ignore lint/suspicious/noArrayIndexKey: steps only come after
        <OneStep key={i} step={s} />
      ))}
      {files.size ? (
        <ul className="grid gap-0.5 text-xs text-muted-foreground">
          {[...files].map(([path, change]) => (
            <li key={path}>
              {change} <span className="font-mono">{path}</span>
            </li>
          ))}
        </ul>
      ) : null}
      {status === "running" ? (
        <p className="animate-wait text-sm text-muted-foreground">
          {now(events)}
        </p>
      ) : (
        <Ended turn={turn} undoable={last && files.size > 0} waits={waits} />
      )}
    </article>
  );
}

function OneStep({ step }: { step: Step }) {
  if (step.is === "text") return <MarkdownText text={step.text} />;
  if (step.is === "failure")
    return <p className="text-sm text-destructive">{step.text}</p>;
  if (step.is === "problems")
    return (
      <div className="rounded-lg border p-3 text-sm">
        <p className="font-medium">The checks found</p>
        <ul className="mt-1 list-disc pl-5">
          {step.problems.map((p) => (
            <li key={p}>{p}</li>
          ))}
        </ul>
      </div>
    );
  const last = step.tools.at(-1);
  const more = step.tools.length - 1;
  return (
    <details className="group min-w-0 text-xs text-muted-foreground">
      <summary className="flex cursor-pointer items-center gap-1">
        <ChevronRight className="size-3.5 shrink-0 group-open:rotate-90" />
        <span className="truncate font-mono">{last?.text}</span>
        {more ? <span className="shrink-0">and {more} more</span> : null}
      </summary>
      <ul className="mt-1 grid gap-0.5 pl-5 font-mono">
        {step.tools.map((t) => (
          <li
            key={t.id}
            className={cn("break-all", t.ok === false && "text-destructive")}
          >
            {t.text}
          </li>
        ))}
      </ul>
    </details>
  );
}

function Ended({
  turn: { id, status, held },
  undoable,
  waits,
}: {
  turn: Turn["turn"];
  undoable: boolean;
  waits: boolean;
}) {
  const accept = useWork(
    () => ask<{ more: string[] }>(`/turns/${id}/accept`, { method: "POST" }),
    ({ more }) =>
      more.length ? "Accepted. More waits under Access, Changes" : "Accepted",
  );
  const undo = useWork(
    () => ask(`/turns/${id}/undo`, { body: {} }),
    () => "Undone",
  );
  const [tone, text] =
    typeof status === "object"
      ? ENDED[status.ended]
      : status === "undone"
        ? (["wait", "Undone"] as const)
        : (["wait", "It broke off, so what it left is not known"] as const);
  const busy = accept.isPending || undo.isPending;
  return (
    <footer className="grid gap-2">
      {waits && held.length ? (
        <ul className="list-disc rounded-lg border p-3 pl-7 text-sm">
          {held.map((h) => (
            <li key={h}>{h}</li>
          ))}
        </ul>
      ) : null}
      <div className="flex items-center gap-2 text-sm">
        <StatusIcon status={tone} />
        <span className="grow">{text}</span>
        {undoable && typeof status === "object" ? (
          <Button
            size="xs"
            variant="ghost"
            disabled={busy}
            onClick={() => undo.mutate(undefined)}
          >
            <Undo2 /> Undo
          </Button>
        ) : null}
        {waits ? (
          <Button
            size="xs"
            disabled={busy}
            onClick={() => accept.mutate(undefined)}
          >
            <Check /> Accept
          </Button>
        ) : null}
      </div>
    </footer>
  );
}
