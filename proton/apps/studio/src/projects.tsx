// The project's name in the header, and from there to another project.

import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from "@atom/ui/alert-dialog";
import { Button } from "@atom/ui/button";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@atom/ui/dropdown-menu";
import { useQuery } from "@tanstack/react-query";
import { ChevronDown, FolderOpen } from "lucide-react";
import * as React from "react";
import { toast } from "sonner";
import type { Project } from "./project";
import { ask } from "./server";

export function ProjectMenu({ project }: { project: Project }) {
  const { data } = useQuery({
    queryKey: ["projects"],
    queryFn: () =>
      ask<{ windows: boolean; recent: { dir: string; label: string }[] }>(
        "/projects",
      ),
  });
  const [leaving, setLeaving] = React.useState<{
    dir?: string;
    stops: string[];
  } | null>(null);
  const open = (dir?: string, how?: { beside?: boolean; sure?: boolean }) =>
    ask<{ stops: string[] }>("/projects", { body: { dir, ...how } }).then(
      ({ stops }) => setLeaving(stops.length > 0 ? { dir, stops } : null),
      (e) => toast.error(e.message),
    );

  // A page in a browser has no other windows to open.
  if (!data?.windows) {
    return (
      <span className="font-semibold" title={project.dir}>
        {project.name}
      </span>
    );
  }
  const beside = (e: React.MouseEvent) => ({ beside: e.ctrlKey || e.metaKey });
  return (
    <>
      <DropdownMenu>
        <DropdownMenuTrigger asChild>
          <Button variant="ghost" title={project.dir} className="font-semibold">
            {project.name} <ChevronDown />
          </Button>
        </DropdownMenuTrigger>
        <DropdownMenuContent align="start" className="w-72">
          {data.recent.length > 0 ? (
            <>
              <DropdownMenuLabel>Opened lately</DropdownMenuLabel>
              {data.recent.map((r) => (
                <DropdownMenuItem
                  key={r.dir}
                  onClick={(e) => open(r.dir, beside(e))}
                >
                  {r.label}
                </DropdownMenuItem>
              ))}
              <DropdownMenuSeparator />
            </>
          ) : null}
          <DropdownMenuItem onClick={(e) => open(undefined, beside(e))}>
            <FolderOpen /> Open a folder…
          </DropdownMenuItem>
          <p className="px-2 py-1 text-xs text-muted-foreground">
            With Ctrl or ⌘ held, in a new window
          </p>
        </DropdownMenuContent>
      </DropdownMenu>
      <AlertDialog open={!!leaving} onOpenChange={() => setLeaving(null)}>
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>Leave {project.name}?</AlertDialogTitle>
            <AlertDialogDescription>
              {[
                leaving?.stops.includes("app") && "The app that runs stops.",
                leaving?.stops.includes("agent") &&
                  "The agent stops before it is done.",
              ]
                .filter(Boolean)
                .join(" ")}{" "}
              In a new window, this one goes on.
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel>Cancel</AlertDialogCancel>
            <Button
              variant="outline"
              onClick={() => open(leaving?.dir, { beside: true })}
            >
              New window
            </Button>
            <AlertDialogAction
              onClick={() => open(leaving?.dir, { sure: true })}
            >
              Leave
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </>
  );
}
