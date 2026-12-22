import { Button } from "@atom/ui/button";
import { useNavigation } from "@atom/ui/navigation";
import * as React from "react";
import { useAgents } from "../agent-context";
import { useRun } from "../running";
import { ask } from "../server";
import { inTurn, useWork } from "../work";
import { ScreenList } from "./screen-list";
import type { Ui } from "./ui";

const SAID = {
  working: [
    "The UI is being made",
    "A browser opens each screen as people of each role. All of them open on the canvas when they are ready.",
  ],
  waiting: [
    "The agent waits",
    "It may need an answer from you. If it is done, have it go on with what is still open here, or look at what is there.",
  ],
  none: [
    "The agent stopped",
    "What it made is kept. Have it go on, or look at what is there.",
  ],
};

/** The screens as the agent makes and checks them. Studio says when all of
 * them are made. */
export function Making({ ui }: { ui: Ui }) {
  const { agents, setPane, request } = useAgents();
  const { navigate } = useNavigation();
  const run = useRun();
  const [turn] = React.useState(inTurn);
  const goOn = useWork(async () => {
    await turn.kept();
    await request({ task: "build_ui" });
  });
  const stop = () => ask("/ui/ideas", { method: "PUT", body: { stop: true } });
  const show = async () => {
    // The canvas shows the app as it runs.
    if (!run.data?.on) ask("/run", { body: {} }).catch(() => {});
    await stop();
    navigate("/ui?view=canvas");
  };
  const good = ui.made.filter((p) => p.stands === "valid").length;
  const [title, text] = SAID[agents];
  return (
    <div className="mx-auto grid max-w-3xl gap-4 p-6">
      <header className="grid gap-1">
        <h1 className="text-2xl font-semibold tracking-tight">{title}</h1>
        <p className="text-sm text-muted-foreground">{text}</p>
      </header>
      <section className="grid gap-2 rounded-lg border bg-card p-4">
        <h2 className="text-sm font-medium">
          {good} of {ui.made.length} hold
        </h2>
        <ScreenList ui={ui} choose turn={turn} />
      </section>
      <div className="flex gap-2">
        {agents === "none" ? null : (
          <Button variant="outline" onClick={() => setPane(true)}>
            Show the agent
          </Button>
        )}
        {agents === "working" ? null : (
          <Button disabled={goOn.isPending} onClick={() => goOn.mutate()}>
            Have it go on
          </Button>
        )}
        {ui.settings.dev.trim() ? (
          <Button variant="outline" onClick={show}>
            Open the canvas now
          </Button>
        ) : null}
        <Button variant="ghost" onClick={stop}>
          Back to the look
        </Button>
      </div>
    </div>
  );
}
