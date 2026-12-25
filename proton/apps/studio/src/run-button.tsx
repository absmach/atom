import { Button } from "@atom/ui/button";
import { ExternalLink, Play, Square } from "lucide-react";
import type { Project } from "./project";
import { said, useRun, useStart, useStop } from "./running";

/** The app as it runs, from any page: start it, open it, stop it. */
export function RunButton({ project }: { project: Project }) {
  const { data } = useRun();
  const start = useStart();
  const stop = useStop();
  // What a run said is kept after it ends.
  const url = data?.on ? said(data.heard.web, "ready") : undefined;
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
