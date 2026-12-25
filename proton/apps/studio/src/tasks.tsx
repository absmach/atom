import { Button } from "@atom/ui/button";
import { Copy, RotateCcw, X } from "lucide-react";
import { toast } from "sonner";
import { ask } from "./server";
import { StatusIcon } from "./status";
import { useWork } from "./work";

/** What was asked for in Studio and left for an agent that the person runs
 * in a terminal of their own. */
export type Left = {
  id: number;
  said: string;
  state: "open" | "taken" | "done";
  /** What the agent said of it at the end. */
  report: string;
};

/** What the person tells that agent. */
export const TELL = "Do what waits in Studio";

const SAID = {
  open: "Waits for your agent",
  taken: "Your agent is on it",
  done: "Done",
};

/** Which agents would take what is left, or that there is none. */
export function Outside({ names }: { names: string[] }) {
  const each = [...new Set(names)].map((name) => {
    const n = names.filter((other) => other === name).length;
    return n > 1 ? `${n} × ${name}` : name;
  });
  return (
    <p className="flex items-center gap-2 text-sm text-muted-foreground">
      {each.length ? <StatusIcon status="good" /> : null}
      {each.length
        ? `Connected: ${each.join(", ")}`
        : "No agent is connected. Start yours in this project's folder."}
    </p>
  );
}

export function LeftTasks({
  tasks,
  connected,
}: {
  tasks: Left[];
  /** Whether an agent has Proton's tools, and need not be told of them. */
  connected: boolean;
}) {
  const again = useWork((id: number) => ask(`/tasks/${id}`, { method: "PUT" }));
  const remove = useWork((id: number) =>
    ask(`/tasks/${id}`, { method: "DELETE" }),
  );
  const busy = again.isPending || remove.isPending;
  if (!tasks.length) return null;
  return (
    <section aria-label="For your own terminal" className="grid gap-2 text-sm">
      <h2 className="font-medium">For your own terminal</h2>
      <ol className="grid gap-2">
        {tasks.map((t) => (
          <li key={t.id} className="grid gap-1 rounded-lg border p-3">
            <p className="whitespace-pre-wrap">{t.said}</p>
            {t.report ? (
              <p className="whitespace-pre-wrap text-muted-foreground">
                {t.report}
              </p>
            ) : null}
            <div className="flex items-center gap-2 text-muted-foreground">
              {t.state === "done" ? <StatusIcon status="good" /> : null}
              <span className="grow">{SAID[t.state]}</span>
              {t.state === "taken" ? (
                <Button
                  size="xs"
                  variant="ghost"
                  title="If the agent that took it ended"
                  disabled={busy}
                  onClick={() => again.mutate(t.id)}
                >
                  <RotateCcw /> Ask again
                </Button>
              ) : null}
              <Button
                size="icon-xs"
                variant="ghost"
                aria-label={`Remove: ${t.said}`}
                title={t.state === "done" ? "Remove" : "Take it back"}
                disabled={busy}
                onClick={() => remove.mutate(t.id)}
              >
                <X />
              </Button>
            </div>
          </li>
        ))}
      </ol>
      {tasks.some((t) => t.state === "open") ? (
        <div className="grid gap-1 rounded-lg bg-muted p-3">
          <p>Tell your agent, in this project's folder:</p>
          <div className="flex items-center gap-2">
            <code className="grow font-mono">{TELL}</code>
            <Button
              size="icon-xs"
              variant="ghost"
              aria-label="Copy"
              title="Copy"
              onClick={() =>
                navigator.clipboard.writeText(TELL).then(
                  () => toast.success("Copied"),
                  () => toast.error("The browser did not let it be copied"),
                )
              }
            >
              <Copy />
            </Button>
          </div>
          {connected ? null : (
            <p className="text-muted-foreground">
              It needs Proton's tools once: the guide says how, under Work with
              a coding agent.
            </p>
          )}
        </div>
      ) : null}
    </section>
  );
}
