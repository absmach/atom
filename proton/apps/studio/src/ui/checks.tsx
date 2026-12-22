import { Button } from "@atom/ui/button";
import { ScanEye, X } from "lucide-react";
import { AskAgent } from "../ask-agent";
import { ask } from "../server";
import { useWork } from "../work";
import { ScreenList } from "./screen-list";
import { problems, type Ui } from "./ui";

/** The screens with something wrong, as a browser saw them last. */
export const wrong = (ui: Ui) =>
  new Set(ui.report.filter((v) => v.problems.length).map((v) => v.screen));

/** Beside the canvas: what a browser found of the UI, opened as people of
 * each role. */
export function Checks({
  ui,
  onShow,
  onClose,
}: {
  ui: Ui;
  onShow: (id: string) => void;
  onClose: () => void;
}) {
  const allowed = !!ui.plan && !ui.error && problems(ui).length === 0;
  const check = useWork(
    () => ask<{ problems: number }>("/ui/check", { method: "POST" }),
    ({ problems }) =>
      problems === 0 ? "No problem was found" : "The browser found problems",
  );
  const good = ui.made.filter((p) => p.stands === "valid").length;
  return (
    <aside
      aria-label="Check"
      className="grid w-96 shrink-0 grid-cols-[minmax(0,1fr)] content-start gap-3 overflow-y-auto border-l bg-card p-4 text-sm"
    >
      <header className="flex items-center gap-2">
        <h2 className="grow font-semibold">
          {good} of {ui.made.length} screens hold
        </h2>
        <Button
          size="icon"
          variant="ghost"
          aria-label="Close"
          onClick={onClose}
        >
          <X />
        </Button>
      </header>
      <p className="text-muted-foreground">
        {allowed
          ? "A browser opens each screen as a person of each role: whether it shows what the rules allow, and offers nothing they refuse."
          : ui.blind.length
            ? "One rule is missing before the UI can work: add it under Look."
            : "The rules no longer allow the screens as planned. Make the UI again, under Look."}
      </p>
      <div className="flex flex-wrap items-center gap-2">
        <Button
          size="sm"
          disabled={!allowed || !!ui.checking || check.isPending}
          onClick={() => check.mutate()}
        >
          <ScanEye /> Check every screen
        </Button>
        {wrong(ui).size && !ui.checking ? (
          <AskAgent task={{ task: "fix_ui" }}>Have the agent fix it</AskAgent>
        ) : null}
        {ui.checking ? <output>Checking: {ui.checking}…</output> : null}
      </div>
      <ScreenList ui={ui} onShow={onShow} />
    </aside>
  );
}
