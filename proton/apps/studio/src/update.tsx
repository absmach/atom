import {
  AlertDialog,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from "@atom/ui/alert-dialog";
import { Button } from "@atom/ui/button";
import { cn } from "@atom/ui/cn";
import { useMutation, useQuery } from "@tanstack/react-query";
import { CircleArrowUp } from "lucide-react";
import * as React from "react";
import { ask } from "./server";

const PAGE = "https://github.com/absmach/atom/releases";
/** Said once while this Studio runs, not on each reload. */
const TOLD = "studio-update-told";

interface Newest {
  found: {
    current: string;
    newest: string | null;
    /** What to do, where Studio cannot replace itself. */
    by_hand: string | null;
  };
  /** A person said "not now" to this version. */
  later: boolean;
  /** Studio has windows of its own, and comes back in the new version. */
  windows: boolean;
}

/** What the update does now, and how much of that is done where it is known. */
interface Progress {
  step: string;
  percent: number | null;
}

/** Says when a newer release is out: as Studio starts, and then in the header.
 * Installs it once a person agrees, which closes every open Studio. Nothing is
 * shown when there is none, or when nobody could say. */
export function Update() {
  const { data } = useQuery({
    queryKey: ["update"],
    queryFn: () => ask<Newest | null>("/update"),
    staleTime: Number.POSITIVE_INFINITY,
    retry: false,
  });
  const version = data?.found.newest;
  return version ? <Offer {...data} version={version} /> : null;
}

function Offer({
  found,
  later,
  windows,
  version,
}: Newest & { version: string }) {
  const [open, setOpen] = React.useState(
    () => !later && sessionStorage.getItem(TOLD) !== version,
  );
  React.useEffect(() => sessionStorage.setItem(TOLD, version), [version]);
  const install = useMutation({
    mutationFn: () => ask<{ said: string }>("/update", { body: { version } }),
  });
  const notNow = () => {
    setOpen(false);
    // Then it is offered again as Studio starts: no harm done.
    ask("/update", { method: "PUT", body: { version } }).catch(() => {});
  };
  const done = install.isSuccess;
  return (
    <>
      <Button size="sm" variant="ghost" onClick={() => setOpen(true)}>
        <CircleArrowUp /> {done ? "Updated" : `${version} is out`}
      </Button>
      <AlertDialog
        open={open}
        onOpenChange={(to) => {
          if (!install.isPending) setOpen(to);
        }}
      >
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>
              {done
                ? `Atom Studio ${version} is installed`
                : `Atom Studio ${version} is out`}
            </AlertDialogTitle>
            <AlertDialogDescription>
              {done
                ? windows
                  ? "This window closes, and opens again in the new version."
                  : "This Studio has closed. Start it again with atom serve."
                : found.by_hand
                  ? `This is ${found.current}. To update, ${found.by_hand}.`
                  : `This is ${found.current}. Updating closes every open Studio, with the apps and agents that run in it${windows ? ", and opens this project again" : ""}. Apps you deployed stay as they are.`}
            </AlertDialogDescription>
          </AlertDialogHeader>
          {install.isPending ? <Installing /> : null}
          {install.data?.said ? (
            <pre className="max-h-48 overflow-auto rounded-md bg-muted p-3 text-xs whitespace-pre-wrap">
              {install.data.said}
            </pre>
          ) : null}
          {install.error ? (
            <p role="alert" className="text-sm text-destructive">
              {install.error.message}
            </p>
          ) : null}
          {done ? null : (
            <AlertDialogFooter>
              <Button
                variant="outline"
                disabled={install.isPending}
                onClick={notNow}
              >
                Not now
              </Button>
              {found.by_hand ? (
                <Button asChild>
                  <a href={PAGE} target="_blank" rel="noreferrer">
                    Open the releases
                  </a>
                </Button>
              ) : (
                <Button
                  disabled={install.isPending}
                  onClick={() => install.mutate()}
                >
                  {install.isPending ? "Updating…" : "Update"}
                </Button>
              )}
            </AlertDialogFooter>
          )}
        </AlertDialogContent>
      </AlertDialog>
    </>
  );
}

/** How far the update is, asked while it is installed. */
function Installing() {
  const { data } = useQuery({
    queryKey: ["update-progress"],
    queryFn: () => ask<Progress | null>("/update/progress"),
    refetchInterval: 500,
    // Not that of an update that failed before.
    gcTime: 0,
    // It goes on also when one of these is not answered.
    retry: false,
  });
  const step = data?.step ?? "Starting";
  const percent = data?.percent ?? null;
  return (
    <div className="grid gap-1.5 text-sm">
      <p className="flex justify-between gap-3">
        <span className="min-w-0 break-words">{step}…</span>
        {percent === null ? null : (
          <span className="text-muted-foreground tabular-nums">{percent}%</span>
        )}
      </p>
      <div
        role="progressbar"
        aria-label={step}
        aria-valuemin={0}
        aria-valuemax={100}
        aria-valuenow={percent ?? undefined}
        className="h-1.5 overflow-hidden rounded-full bg-muted"
      >
        <div
          // A step begins at its own start, not at the end of the last one.
          key={step}
          className={cn(
            "h-full rounded-full bg-primary transition-[width] duration-500",
            percent === null && "w-full animate-pulse",
          )}
          style={percent === null ? undefined : { width: `${percent}%` }}
        />
      </div>
    </div>
  );
}
