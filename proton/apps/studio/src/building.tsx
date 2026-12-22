import { Button } from "@atom/ui/button";
import { cn } from "@atom/ui/cn";
import { useNavigation } from "@atom/ui/navigation";
import { LoaderCircle } from "lucide-react";
import * as React from "react";
import { useAgents } from "./agent-context";
import { useStart } from "./running";
import { StatusIcon } from "./status";
import { type NewAppState, useKeep, useNewApp } from "./wizard";

/** What of the agreed plan is there, as the agent writes it. */
export function Building({ state }: { state: NewAppState }) {
  const { terminals, setPane, request } = useAgents();
  const atWork = !!terminals?.open.length;
  return (
    <div className="grid gap-4">
      <h1 className="text-2xl font-semibold tracking-tight">
        {atWork ? "Your app is being built" : "The agent stopped"}
      </h1>
      <Parts progress={state.progress} atWork={atWork} className="grid gap-2" />
      <p className="text-sm text-muted-foreground">
        {atWork
          ? "It takes some minutes. The agent works in the pane at the right and waits there when it needs an answer, such as whether you trust this folder, which it asks the first time."
          : "What it wrote is kept. Start it again and it goes on from the plan."}
      </p>
      <div className="flex gap-2">
        {atWork ? (
          <Button variant="outline" onClick={() => setPane(true)}>
            Show the agent
          </Button>
        ) : (
          <Button onClick={() => request({ task: "new_app" })}>
            Start it again
          </Button>
        )}
        <BackToPlan state={state} />
      </div>
    </div>
  );
}

function BackToPlan({ state }: { state: NewAppState }) {
  const keep = useKeep();
  const { about, questions } = state.wizard;
  return (
    <Button
      variant="ghost"
      onClick={() =>
        keep("/new-app", {
          method: "PUT",
          body: { stage: "plan", about, questions },
        })
      }
    >
      Back to the plan
    </Button>
  );
}

function Parts({
  progress,
  atWork,
  className,
}: {
  progress: NewAppState["progress"];
  atWork: boolean;
  className: string;
}) {
  const next = progress.findIndex(([, there]) => !there);
  return (
    <ol className={cn("text-sm", className)}>
      {progress.map(([part, there], i) => (
        <li
          key={part}
          className={cn(
            "flex items-center gap-1.5",
            !there && "text-muted-foreground",
          )}
        >
          {there ? (
            <StatusIcon status="good" label="Written" />
          ) : i === next && atWork ? (
            <LoaderCircle className="size-4 animate-spin text-link" />
          ) : (
            <StatusIcon status="quiet" label="Not yet" />
          )}
          {part}
        </li>
      ))}
    </ol>
  );
}

/** While the app is half written, what comes next is the agent's to do: said
 * in place of what the half would need. Nothing once all of it is there. */
export function useBuilding() {
  const { data } = useNewApp();
  const { terminals, setPane } = useAgents();
  const atWork = !!terminals?.open.length;
  if (
    data?.wizard.stage !== "building" ||
    !atWork ||
    data.progress.every(([, there]) => there)
  )
    return null;
  return (
    <div className="flex shrink-0 items-center gap-4 border-b bg-muted/40 px-3 py-1.5 text-sm">
      <span className="font-semibold text-link">Building</span>
      <Parts
        progress={data.progress}
        atWork
        className="flex grow flex-wrap gap-x-4"
      />
      <Button size="sm" variant="outline" onClick={() => setPane(true)}>
        Show the agent
      </Button>
    </div>
  );
}

/** How long everything must stand still to count as built: the agent writes
 * the parts one after another, and may go over them again. */
const STILL_MS = 8000;

/** Once the agreed plan is built and holds, start the app on it and go on to
 * how it should look. */
export function useBuilt(
  step: { tone: string; go: unknown } | undefined,
  /** When the project was last looked at, which each change to it causes. */
  lookedAt: number,
) {
  const { data } = useNewApp();
  const keep = useKeep();
  const { navigate } = useNavigation();
  const start = useStart();
  const built =
    data?.wizard.stage === "building" &&
    data.progress.every(([, there]) => there) &&
    step?.tone === "good" &&
    !!step.go;
  const goOn = React.useEffectEvent(async () => {
    if (!data) return;
    const { about, questions } = data.wizard;
    await keep("/new-app", {
      method: "PUT",
      body: { stage: "done", about, questions },
    });
    start.mutate();
    navigate("/ui");
  });
  // biome-ignore lint/correctness/useExhaustiveDependencies: another change to the project starts the wait anew
  React.useEffect(() => {
    if (!built) return;
    const wait = setTimeout(goOn, STILL_MS);
    return () => clearTimeout(wait);
  }, [built, lookedAt]);
}
