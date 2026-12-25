import { Button } from "@atom/ui/button";
import { Link } from "@atom/ui/navigation";
import { ExternalLink, Play, Square } from "lucide-react";
import { Dot, type Next, PATHS } from "./next";
import type { Project } from "./project";
import { said, useRun, useStart, useStop } from "./running";

/** The app as it runs, from any page: start it, open it, stop it. Its name
 * leads to who may sign in and what it says. */
export function RunButton({
  project,
  current,
  tone,
}: {
  project: Project;
  current: boolean;
  tone?: Next["tones"]["run"];
}) {
  const { data } = useRun();
  const start = useStart();
  const stop = useStop();
  const url = said(data?.heard.web ?? null, "ready");
  return (
    <div className="mr-1 flex items-center rounded-md border">
      {data?.on ? (
        <Button
          size="icon"
          variant="ghost"
          className="text-destructive hover:text-destructive"
          aria-label="Stop the app"
          title="Stop the app"
          disabled={stop.isPending}
          onClick={() => stop.mutate()}
        >
          <Square />
        </Button>
      ) : (
        <Button
          size="icon"
          variant="ghost"
          className="text-success hover:text-success"
          aria-label="Run the app"
          title="Run the app"
          disabled={!data || start.isPending || project.schema === null}
          onClick={() => start.mutate()}
        >
          <Play />
        </Button>
      )}
      <Link
        href={PATHS.run}
        aria-current={current ? "page" : undefined}
        title="Who may sign in, and what the app says"
        className="flex h-8 items-center px-2 text-sm font-medium text-muted-foreground hover:text-foreground aria-[current=page]:text-link"
      >
        Run
        <Dot tone={tone} />
      </Link>
      {url ? (
        <Button size="icon" variant="ghost" asChild>
          <a
            href={url}
            target="_blank"
            rel="noreferrer"
            aria-label="Open the app"
            title="Open the app"
          >
            <ExternalLink />
          </a>
        </Button>
      ) : null}
    </div>
  );
}
