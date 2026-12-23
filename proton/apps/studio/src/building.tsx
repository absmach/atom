import { Button } from "@atom/ui/button";
import { useNavigation } from "@atom/ui/navigation";
import * as React from "react";
import { useAgents } from "./agent-context";
import { Mark } from "./mark";
import { Parts } from "./parts";
import { type NewAppState, useKeep, useNewApp, useParts } from "./wizard";

const SAID = {
  working: [
    "Your app is being built",
    "It takes some minutes. The agent works in the pane at the right.",
  ],
  waiting: [
    "The agent waits",
    "It may need an answer, such as whether you trust this folder, which it asks the first time. If it is done, tell it what is still open here.",
  ],
  none: [
    "The agent stopped",
    "What it wrote is kept. Start it again and it goes on from the plan.",
  ],
};

/** What of the agreed plan is there, as the agent writes it. */
export function Building({ state }: { state: NewAppState }) {
  const { agents } = useAgents();
  const { data: parts } = useParts(true);
  const [title, text] = SAID[agents];
  return (
    <div className="grid gap-4">
      <h1 className="flex items-center gap-3 text-2xl font-semibold tracking-tight">
        <Mark turning={agents === "working"} className="size-10" />
        {title}
      </h1>
      <Parts
        parts={parts ?? []}
        working={agents === "working"}
        className="grid gap-2"
      />
      <p className="text-sm text-muted-foreground">{text}</p>
      <div className="flex gap-2">
        <TheAgent />
        <BackToPlan state={state} />
      </div>
    </div>
  );
}

function TheAgent({ size }: { size?: "sm" }) {
  const { agents, setPane, request } = useAgents();
  return agents === "none" ? (
    <Button size={size} onClick={() => request({ task: "new_app" })}>
      Start it again
    </Button>
  ) : (
    <Button size={size} variant="outline" onClick={() => setPane(true)}>
      Show the agent
    </Button>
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

/** While the app is half written, what comes next is the agent's to do: said
 * in place of what the half would need. Nothing once Studio went on. */
export function useBuilding() {
  const { data } = useNewApp();
  const { agents } = useAgents();
  const building = data?.wizard.stage === "building";
  const { data: parts } = useParts(building);
  if (!building || !parts) return null;
  return (
    <div className="flex shrink-0 items-center gap-4 border-b bg-muted/40 px-3 py-1.5 text-sm">
      <span className="font-semibold text-link">Building</span>
      <Parts
        parts={parts}
        working={agents === "working"}
        short
        className="flex grow flex-wrap gap-x-4"
      />
      <TheAgent size="sm" />
    </div>
  );
}

/** Once Studio says that the app is built, and runs it, go on to how it
 * should look. */
export function useBuilt() {
  const { data } = useNewApp();
  const { navigate } = useNavigation();
  const stage = data?.wizard.stage;
  const was = React.useRef(stage);
  const goOn = React.useEffectEvent(() => navigate("/ui"));
  // biome-ignore lint/correctness/useExhaustiveDependencies: an effect event is never one
  React.useEffect(() => {
    if (was.current === "building" && stage === "done") goOn();
    was.current = stage;
  }, [stage]);
}
