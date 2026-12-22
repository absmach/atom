import { cn } from "@atom/ui/cn";
import { ArrowRight } from "lucide-react";
import { useAgents } from "./agent-context";

/** What tells them apart, for who has more than one. */
const ABOUT: Record<string, string> = {
  claude: "Anthropic's agent, with your Claude account",
  codex: "OpenAI's agent, with your ChatGPT account",
  opencode: "Open source, with the model you set up in it",
  pi: "Open source and small, with the model you set up in it",
};

/** The first step of a new app: who asks, plans and builds. */
export function ChooseAgent() {
  const { terminals, installed, choose } = useAgents();
  if (!terminals) return null;
  return (
    <div className="grid gap-4">
      <header className="grid gap-1">
        <h1 className="text-2xl font-semibold tracking-tight">
          Which agent do you want to work with?
        </h1>
        <p className="text-sm text-muted-foreground">
          It asks what is still open, drafts the plan and writes the app, with
          your own account and settings. You can change it later.
        </p>
      </header>
      <div className="grid gap-2 sm:grid-cols-2">
        {terminals.agents.map((a) => (
          <button
            key={a.kind}
            type="button"
            disabled={!a.installed}
            className={cn(
              "group flex items-center gap-3 rounded-xl border p-4 text-left",
              a.installed ? "bg-card hover:border-link" : "border-dashed",
            )}
            onClick={() => choose(a.kind)}
          >
            <span className="grid grow gap-0.5">
              <span
                className={cn(
                  "font-medium",
                  !a.installed && "text-muted-foreground",
                )}
              >
                {a.label}
              </span>
              <span className="text-sm text-muted-foreground">
                {a.installed
                  ? ABOUT[a.kind]
                  : `Not installed: ${a.kind} was not found on this machine`}
              </span>
            </span>
            {a.installed ? (
              <ArrowRight className="size-4 text-muted-foreground group-hover:text-link" />
            ) : null}
          </button>
        ))}
      </div>
      {installed.length ? null : (
        <p className="text-sm text-destructive">
          Install one of them, then open Studio again.
        </p>
      )}
    </div>
  );
}
