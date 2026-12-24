import { Button } from "@atom/ui/button";
import { cn } from "@atom/ui/cn";
import { Link, useNavigation } from "@atom/ui/navigation";
import { useQuery } from "@tanstack/react-query";
import { useBuilding, useBuilt } from "./building";
import type { Project } from "./project";
import { ask } from "./server";
import { useWork } from "./work";

type Tone = "good" | "wait" | "bad" | "quiet";
export type Tab = "design" | "data" | "access" | "ui" | "run";
export type Next = {
  step: {
    text: string;
    tone: Tone;
    go: [string, { tab: Tab; access: string | null; ui: string | null }] | null;
  };
  skippable: boolean;
  tones: Record<Tab, Tone>;
};

export const PATHS: Record<Tab, string> = {
  design: "/",
  data: "/data",
  access: "/access",
  ui: "/ui",
  run: "/run",
};
const COLORS: Record<Tone, string> = {
  good: "text-emerald-600 dark:text-emerald-400",
  wait: "text-amber-600 dark:text-amber-400",
  bad: "text-destructive",
  quiet: "text-muted-foreground/50",
};
const SAID: Record<Tone, string> = {
  good: "in order",
  wait: "waits for you",
  bad: "has a problem",
  quiet: "nothing to say yet",
};

/** The canvas, with what a browser found of its screens beside it. */
export const CHECK = "?view=canvas&panel=check";

export function useNext(enabled = true) {
  return useQuery({
    enabled,
    queryKey: ["next"],
    queryFn: ({ signal }) => ask<Next>("/next", { signal }),
  });
}

/** How a tab stands. */
export function Dot({ tone }: { tone?: Tone }) {
  if (!tone) return null;
  return (
    <span
      role="img"
      aria-label={SAID[tone]}
      title={SAID[tone]}
      className={cn("ml-1.5 size-1.5 rounded-full bg-current", COLORS[tone])}
    />
  );
}

/** The one line that says what to do now, and the way there. */
export function NextLine({ project }: { project: Project }) {
  const { data, error, isFetching } = useNext();
  const building = useBuilding();
  useBuilt();
  const { pathname, search } = useNavigation();
  const skip = useWork(
    (skip: boolean) => ask("/ui/skip", { method: "PUT", body: { skip } }),
    () => "Kept with the project",
  );
  if (project.empty) return null;
  if (building) return building;
  if (!data && !error) return null;
  if (!data) {
    return (
      <p className="border-b px-3 py-2 text-sm text-destructive">
        {error?.message}
      </p>
    );
  }
  const { step } = data;
  const view = step.go?.[1].access ?? step.go?.[1].ui;
  const first = view === "who";
  const query =
    view === "check" ? CHECK : view && !first ? `?view=${view}` : "";
  const to = step.go ? PATHS[step.go[1].tab] + query : null;
  const here = pathname + (search.size ? `?${search}` : "");
  return (
    <div className="flex min-h-10 items-center gap-3 border-b bg-muted/40 px-3 py-1 text-sm">
      <strong className={COLORS[step.tone]}>Next</strong>
      <span
        aria-live="polite"
        title={step.text}
        className={cn("min-w-0 grow truncate", isFetching && "opacity-60")}
      >
        {step.text}
      </span>
      {data.skippable ? (
        <Button
          size="sm"
          variant="ghost"
          disabled={skip.isPending}
          title="The app can run without a UI of its own"
          onClick={() => skip.mutate(true)}
        >
          Skip the UI
        </Button>
      ) : project.skips_ui && pathname === PATHS.ui ? (
        <Button
          size="sm"
          variant="ghost"
          disabled={skip.isPending}
          onClick={() => skip.mutate(false)}
        >
          Stop skipping the UI
        </Button>
      ) : null}
      {to && to !== here ? (
        <Button size="sm" asChild>
          <Link href={to}>{step.go?.[0]}</Link>
        </Button>
      ) : null}
    </div>
  );
}
