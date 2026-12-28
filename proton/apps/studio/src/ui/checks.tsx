import { Button } from "@atom/ui/button";
import { Link } from "@atom/ui/navigation";
import { ScanEye, X } from "lucide-react";
import { AskAgent } from "../ask-agent";
import { ask } from "../server";
import type { Part } from "../wizard";
import { useWork } from "../work";
import { ScreenList } from "./screen-list";
import { problems, type Ui } from "./ui";

/** The screens with something wrong, as a browser saw them last. */
export const wrong = (ui: Ui) =>
  new Set(ui.report.filter((v) => v.problems.length).map((v) => v.screen));

const screens = (n: number) => `${n} ${n === 1 ? "screen" : "screens"}`;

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
  const bad = wrong(ui).size;
  const count = (stands: Part["stands"]) =>
    ui.made.filter((p) => p.stands === stands).length;
  // Opened by nobody yet, or not as each of its roles.
  const unopened =
    count("missing") +
    ui.made.filter((p) => p.stands === "invalid" && !wrong(ui).has(p.name))
      .length;
  const stale = count("stale");
  const checking = !!ui.checking || check.isPending;
  return (
    <aside
      aria-label="Check"
      className="grid w-96 shrink-0 grid-cols-[minmax(0,1fr)] content-start gap-3 overflow-y-auto border-l bg-card p-4 text-sm"
    >
      <header className="flex items-center gap-2">
        <h2 className="grow font-semibold">
          {checking
            ? "Checking…"
            : bad
              ? `${screens(bad)} ${bad === 1 ? "has" : "have"} a problem`
              : unopened
                ? `${screens(unopened)} not checked yet`
                : stale
                  ? "Changed since the last check"
                  : "No problem found"}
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
        {allowed ? (
          "A browser opens each screen as a person of each role: whether it shows what the rules allow, and offers nothing they refuse."
        ) : (
          <>
            {ui.blind.length
              ? "One rule is missing before the UI can work."
              : "The rules no longer allow the screens as planned."}{" "}
            <Link
              href="/app?view=look"
              className="text-link underline underline-offset-2"
            >
              {ui.blind.length ? "Add it" : "Make the UI again"}
            </Link>
          </>
        )}
      </p>
      <div className="flex flex-wrap items-center gap-2">
        <Button
          size="sm"
          disabled={!allowed || checking}
          onClick={() => check.mutate()}
        >
          <ScanEye /> Check every screen
        </Button>
        {bad && !checking ? (
          <AskAgent task={{ task: "fix_ui" }}>Have the agent fix it</AskAgent>
        ) : null}
        {ui.checking ? <output>Checking: {ui.checking}…</output> : null}
      </div>
      {stale && (bad || unopened) && !checking ? (
        <p className="text-muted-foreground">
          The UI changed since {screens(stale)} {stale === 1 ? "was" : "were"}{" "}
          checked.
        </p>
      ) : null}
      <ScreenList ui={ui} onShow={onShow} />
    </aside>
  );
}
