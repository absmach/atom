import { Button } from "@atom/ui/button";
import { ask } from "../server";
import { useWork } from "../work";
import type { Ui } from "./ui";

/** The one rule every UI needs, where it is missing: what it is for, and a
 * button that adds it. Nothing where it is there. */
export function SeeTenant({ ui }: { ui: Ui }) {
  const add = useWork(
    () => ask<{ file: string }>("/ui/see-tenant", { method: "POST" }),
    ({ file }) => `Added to ${file}`,
  );
  if (!ui.blind.length) return null;
  const who = ui.blind.includes("member")
    ? "nobody can"
    : `${ui.blind.join(", ")} cannot`;
  return (
    <section
      aria-label="A rule is missing"
      className="flex flex-wrap items-center gap-3 rounded-lg border border-amber-500/40 bg-amber-500/10 p-3 text-sm"
    >
      <p className="min-w-64 grow basis-0">
        <strong>One rule is missing.</strong> The UI tells people which space
        they are in, and {who} read that yet. The rule shows a space to its own
        members only.
      </p>
      <Button
        size="sm"
        disabled={add.isPending}
        onClick={() => add.mutate(undefined)}
      >
        Add this rule
      </Button>
    </section>
  );
}
