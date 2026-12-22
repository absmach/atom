"use client";

import { Button } from "@atom/ui/button";
import { cn } from "@atom/ui/cn";
import { MarkdownText } from "@atom/ui/markdown";
import { Textarea } from "@atom/ui/textarea";
import { Check, CircleAlert, Send, Square, Undo2, X } from "lucide-react";
import * as React from "react";
import {
  type AgentEvent,
  type Outcome,
  read,
  type Step,
  type Turn,
  waits,
} from "./events";

export * from "./events";

const SAID: Record<Outcome, string> = {
  done: "Done",
  failing: "Checks still fail",
  failed: "The agent failed",
  out_of_time: "It took too long",
  waiting: "Waits for you",
  stopped: "Stopped",
};
const GOOD = "text-emerald-700 dark:text-emerald-400";
const WAIT = "text-amber-700 dark:text-amber-400";

export type Actions = {
  onUndo: (turn: Turn) => void;
  onAccept: (turn: Turn) => void;
  /** Choose what of an interrupted turn is put back. */
  onRecover?: (turn: Turn) => void;
  /** Put the files back as they were before the recovery. */
  onUnrecover?: (turn: Turn) => void;
  /** While one is on its way. */
  busy: boolean;
};

/** One turn: what was asked, what the agent did, and what came of it. */
export function TurnView({
  turn,
  events,
  label,
  last,
  actions,
}: {
  turn: Turn;
  events: AgentEvent[];
  /** The agent's name. */
  label: string;
  /** Whether it is the one that can be undone. */
  last: boolean;
  actions: Actions;
}) {
  const { steps, files, used } = React.useMemo(() => read(events), [events]);
  const outcome = typeof turn.status === "object" ? turn.status.ended : null;
  const undone = turn.status === "undone";
  const interrupted = turn.status === "interrupted";
  const recovered = turn.status === "recovered";
  const asks = last && waits(turn);
  return (
    <article
      aria-label={`Turn ${turn.id}`}
      className={cn("grid gap-3 text-sm", undone && "opacity-60")}
    >
      <p className="ml-8 justify-self-end rounded-lg bg-tint px-3 py-2 whitespace-pre-wrap [overflow-wrap:anywhere]">
        {turn.prompt}
      </p>
      {steps.map((step, i) => (
        // biome-ignore lint/suspicious/noArrayIndexKey: steps are only ever added
        <StepView key={i} step={step} running={turn.status === "running"} />
      ))}
      {turn.status === "running" ? (
        <output className="flex items-center gap-2 text-muted-foreground">
          <span className="size-2 animate-pulse rounded-full bg-amber-500" />
          {label} is at work
        </output>
      ) : null}
      {files.length > 0 ? (
        <details>
          <summary className="cursor-pointer text-muted-foreground">
            {files.length} {files.length === 1 ? "file" : "files"} changed
          </summary>
          <ul className="mt-1 grid gap-0.5 pl-4 font-mono text-xs">
            {files.map(([path, change]) => (
              <li key={path} className="[overflow-wrap:anywhere]">
                {path}
                {change === "changed" ? null : (
                  <span className="text-muted-foreground"> {change}</span>
                )}
              </li>
            ))}
          </ul>
        </details>
      ) : null}
      {asks && interrupted ? (
        <section className="grid gap-2 rounded-lg border border-amber-500/50 p-3">
          <h3 className="font-semibold">The agent stopped without a word</h3>
          <p className="text-muted-foreground">
            What it left is not known for sure, so it cannot simply be undone.
            Look at the files that differ and choose what to put back, or keep
            them as they are.
          </p>
          <div className="flex gap-2">
            {actions.onRecover ? (
              <Button
                size="sm"
                disabled={actions.busy}
                onClick={() => actions.onRecover?.(turn)}
              >
                <Undo2 /> Choose what to put back
              </Button>
            ) : null}
            <Button
              size="sm"
              variant="outline"
              disabled={actions.busy}
              onClick={() => actions.onAccept(turn)}
            >
              <Check /> Keep the files
            </Button>
          </div>
        </section>
      ) : null}
      {asks && turn.held.length > 0 ? (
        <section className="grid gap-2 rounded-lg border border-amber-500/50 p-3">
          <h3 className="font-semibold">Do you agree to this?</h3>
          <ul className="grid list-disc gap-1 pl-5">
            {turn.held.map((h) => (
              <li key={h}>{h}</li>
            ))}
          </ul>
          <div className="flex gap-2">
            <Button
              size="sm"
              disabled={actions.busy}
              onClick={() => actions.onAccept(turn)}
            >
              <Check /> Accept
            </Button>
            <Button
              size="sm"
              variant="outline"
              disabled={actions.busy}
              onClick={() => actions.onUndo(turn)}
            >
              <Undo2 /> Undo
            </Button>
          </div>
        </section>
      ) : null}
      {outcome || undone || interrupted || recovered ? (
        <footer className="flex min-h-7 items-center gap-2 text-xs text-muted-foreground">
          <span
            className={cn(
              "font-medium",
              outcome === "done" && GOOD,
              (outcome === "waiting" || interrupted) && WAIT,
              outcome &&
                ["failing", "failed", "out_of_time"].includes(outcome) &&
                "text-destructive",
            )}
          >
            {outcome
              ? SAID[outcome]
              : interrupted
                ? "Interrupted"
                : recovered
                  ? "Recovered"
                  : "Undone"}
          </span>
          {used.output > 0 ? (
            <span>
              {(used.input + used.output).toLocaleString("en")} tokens
              {used.cost ? `, $${used.cost.toFixed(2)}` : ""}
            </span>
          ) : null}
          {last && recovered && actions.onUnrecover ? (
            <Button
              size="xs"
              variant="ghost"
              className="ml-auto"
              title="Put the files back as they were before the recovery"
              disabled={actions.busy}
              onClick={() => actions.onUnrecover?.(turn)}
            >
              <Undo2 /> Undo the recovery
            </Button>
          ) : null}
          {last && outcome && !asks && files.length > 0 ? (
            <Button
              size="xs"
              variant="ghost"
              className="ml-auto"
              title="Put every file back as it was before"
              disabled={actions.busy}
              onClick={() => actions.onUndo(turn)}
            >
              <Undo2 /> Undo
            </Button>
          ) : null}
        </footer>
      ) : null}
    </article>
  );
}

function StepView({ step, running }: { step: Step; running: boolean }) {
  switch (step.kind) {
    case "text":
      return (
        <MarkdownText
          text={step.text}
          href={(to) => (/^https?:/.test(to) ? to : null)}
        />
      );
    case "tool": {
      const { tool, end } = step;
      const line = (
        <>
          {end ? (
            end.ok ? (
              <Check aria-label="Worked" className={cn("size-3.5", GOOD)} />
            ) : (
              <X
                aria-label="Failed"
                className="size-3.5 shrink-0 text-destructive"
              />
            )
          ) : (
            <span
              className={cn(
                "size-1.5 shrink-0 rounded-full bg-amber-500",
                running && "animate-pulse",
              )}
            />
          )}
          <span className="font-medium">{tool.name}</span>
          <code title={tool.about} className="min-w-0 truncate">
            {tool.about}
          </code>
        </>
      );
      const look =
        "flex items-center gap-2 text-xs text-muted-foreground [&>svg]:shrink-0";
      return end?.output ? (
        <details className="min-w-0">
          <summary className={cn(look, "cursor-pointer")}>{line}</summary>
          <pre className="mt-1 max-h-60 overflow-auto rounded-md border bg-muted p-2 text-xs whitespace-pre-wrap [overflow-wrap:anywhere]">
            {end.output}
          </pre>
        </details>
      ) : (
        <p className={look}>{line}</p>
      );
    }
    case "failure":
      return (
        <p role="alert" className="flex gap-2 text-destructive">
          <CircleAlert className="mt-0.5 size-4 shrink-0" />
          <span className="min-w-0 [overflow-wrap:anywhere]">{step.text}</span>
        </p>
      );
    case "repair":
      return (
        <p className="text-muted-foreground">
          Sent back to the agent
          {step.round > 1 ? `, for the ${step.round}. time` : ""}
        </p>
      );
    case "checks":
      return <Checks result={step.result} running={running} />;
  }
}

function Checks({
  result,
  running,
}: {
  result: Extract<Step, { kind: "checks" }>["result"];
  running: boolean;
}) {
  if (!result)
    return running ? (
      <p className="text-muted-foreground">Checking…</p>
    ) : (
      <p className="text-muted-foreground">The checks did not end</p>
    );
  const { problems, before } = result;
  const old = before > 0 ? `; ${before} failed before already` : "";
  if (problems.length === 0)
    return (
      <p className={cn("flex items-center gap-2", GOOD)}>
        <Check className="size-4" /> Nothing new fails{old}
      </p>
    );
  return (
    <section className="grid gap-1 rounded-lg border border-destructive/40 p-3">
      <h3 className="font-medium text-destructive">
        {problems.length}{" "}
        {problems.length === 1 ? "check fails" : "checks fail"}
        {old}
      </h3>
      <ul className="grid list-disc gap-1 pl-5 [overflow-wrap:anywhere]">
        {problems.map((p) => (
          <li key={p}>{p}</li>
        ))}
      </ul>
    </section>
  );
}

/** Where the person writes, and stops the agent. */
export function Composer({
  running,
  disabled,
  placeholder,
  onSend,
  onStop,
  children,
}: {
  running: boolean;
  disabled: boolean;
  placeholder: string;
  /** Resolves to whether it was taken: the text stays when it was not. */
  onSend: (text: string) => Promise<boolean>;
  onStop: () => void;
  /** What else there is to choose, beside the button. */
  children?: React.ReactNode;
}) {
  const [text, setText] = React.useState("");
  const [sending, setSending] = React.useState(false);
  const off = disabled || running || sending;
  async function send() {
    if (off || !text.trim()) return;
    setSending(true);
    if (await onSend(text.trim())) setText("");
    setSending(false);
  }
  return (
    <form
      className="grid gap-2 border-t p-3"
      onSubmit={(e) => {
        e.preventDefault();
        send();
      }}
    >
      <Textarea
        aria-label="Message to the agent"
        placeholder={placeholder}
        className="max-h-60 min-h-16"
        value={text}
        disabled={disabled}
        onChange={(e) => setText(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) {
            e.preventDefault();
            send();
          }
        }}
      />
      <div className="flex items-center gap-2">
        {children}
        {running ? (
          <Button
            type="button"
            size="sm"
            variant="outline"
            className="ml-auto"
            onClick={onStop}
          >
            <Square /> Stop
          </Button>
        ) : (
          <Button
            type="submit"
            size="sm"
            className="ml-auto"
            disabled={off || !text.trim()}
          >
            <Send /> Send
          </Button>
        )}
      </div>
    </form>
  );
}
