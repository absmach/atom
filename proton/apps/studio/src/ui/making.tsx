import { Button } from "@atom/ui/button";
import { useNavigation } from "@atom/ui/navigation";
import { LoaderCircle } from "lucide-react";
import * as React from "react";
import { useAgents } from "../agent-context";
import { useRun } from "../running";
import { ask } from "../server";
import { StatusIcon } from "../status";
import type { Ui } from "./ui";

/** The screens as the agent makes and checks them; then the canvas. */
export function Making({ ui }: { ui: Ui }) {
  const { terminals, setPane, request } = useAgents();
  const { navigate } = useNavigation();
  const run = useRun();
  const atWork = !!terminals?.open.length;
  const screens = (ui.plan ?? []).map((s) => {
    const visits = ui.report.filter((v) => v.screen === s.id);
    return {
      ...s,
      seen: visits.length > 0,
      wrong: visits.some((v) => v.problems.length > 0),
    };
  });
  const done = screens.length > 0 && screens.every((s) => s.seen && !s.wrong);
  const show = React.useEffectEvent(() => {
    // The canvas shows the app as it runs.
    if (!run.data?.on) ask("/run", { body: {} }).catch(() => {});
    ask("/ui/ideas", { method: "PUT", body: { making: false } }).then(() =>
      navigate("/ui?view=canvas"),
    );
  });
  // biome-ignore lint/correctness/useExhaustiveDependencies: an effect event is never one
  React.useEffect(() => {
    if (done) show();
  }, [done]);
  const next = screens.findIndex((s) => !s.seen);
  return (
    <div className="mx-auto grid max-w-3xl gap-4 p-6">
      <header className="grid gap-1">
        <h1 className="text-2xl font-semibold tracking-tight">
          {atWork ? "The UI is being made" : "The agent stopped"}
        </h1>
        <p className="text-sm text-muted-foreground">
          {atWork
            ? "Each screen is opened in a browser as people of each role before the next is made. All of them open on the canvas when they are ready."
            : "What it made is kept. Have it go on, or look at what is there."}
        </p>
      </header>
      <ol className="grid gap-2 rounded-lg border bg-card p-4 text-sm">
        {screens.map((s, i) => (
          <li key={s.id} className="flex items-center gap-2">
            {s.seen ? (
              <StatusIcon
                status={s.wrong ? "bad" : "good"}
                label={s.wrong ? "Has problems" : "Checked"}
              />
            ) : i === next && atWork ? (
              <LoaderCircle className="size-4 animate-spin text-link" />
            ) : (
              <StatusIcon status="quiet" label="Not yet" />
            )}
            {s.title}
          </li>
        ))}
      </ol>
      <div className="flex gap-2">
        {atWork ? (
          <Button variant="outline" onClick={() => setPane(true)}>
            Show the agent
          </Button>
        ) : (
          <Button onClick={() => request({ task: "build_ui" })}>
            Have it go on
          </Button>
        )}
        {ui.settings.dev.trim() ? (
          <Button variant="outline" onClick={show}>
            Open the canvas now
          </Button>
        ) : null}
        <Button
          variant="ghost"
          onClick={() =>
            ask("/ui/ideas", { method: "PUT", body: { making: false } })
          }
        >
          Back to the look
        </Button>
      </div>
    </div>
  );
}
