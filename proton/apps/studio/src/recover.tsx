import type { Differs, Evidence, Turn } from "@atom/agent";
import { Button } from "@atom/ui/button";
import { Checkbox } from "@atom/ui/checkbox";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@atom/ui/dialog";
import { useMutation, useQuery } from "@tanstack/react-query";
import * as React from "react";
import { toast } from "sonner";
import { ask } from "./server";

const WHY: Record<Evidence, string> = {
  turns: "The turn's",
  changed_since: "The turn's, changed since",
  later: "Changed after the turn",
  unknown: "Not known",
};

/** Choose which files an interrupted turn left are put back as they were
 * before it. What is surely the turn's is chosen to begin with. */
export function Recover({
  turn,
  onClose,
  onDone,
}: {
  turn: Turn | null;
  onClose: () => void;
  onDone: () => void;
}) {
  const id = turn?.id;
  const plan = useQuery({
    queryKey: ["agent-recovery", id],
    queryFn: ({ signal }) =>
      ask<{ files: Differs[] }>(`/agent/${id}/recovery`, { signal }),
    enabled: id !== undefined,
    staleTime: 0,
    gcTime: 0,
  });
  const files = plan.data?.files ?? [];
  const [chosen, setChosen] = React.useState<Set<string> | null>(null);
  // biome-ignore lint/correctness/useExhaustiveDependencies: a new plan, chosen afresh
  React.useEffect(() => setChosen(null), [plan.data]);
  const picked =
    chosen ?? new Set(files.filter((f) => f.restore).map((f) => f.path));
  const put = useMutation({
    mutationFn: () =>
      ask<{ files: number }>(`/agent/${id}/recover`, {
        body: { only: [...picked] },
      }),
    onSuccess: ({ files }) => {
      toast.success(`Put back ${files} ${files === 1 ? "file" : "files"}`);
      onDone();
      onClose();
    },
    onError: (e) => toast.error(e.message),
  });
  const flip = (path: string, on: boolean) => {
    const next = new Set(picked);
    if (on) next.add(path);
    else next.delete(path);
    setChosen(next);
  };
  return (
    <Dialog open={!!turn} onOpenChange={(open) => !open && onClose()}>
      <DialogContent className="sm:max-w-2xl">
        <DialogHeader>
          <DialogTitle>Recover turn {id}</DialogTitle>
          <DialogDescription>
            These files are not as they were before the turn. Those chosen are
            put back; what they are now is kept, so the recovery can be undone.
          </DialogDescription>
        </DialogHeader>
        {plan.isPending ? (
          <p className="text-sm text-muted-foreground">Comparing the files…</p>
        ) : plan.isError ? (
          <p role="alert" className="text-sm text-destructive">
            {plan.error.message}
          </p>
        ) : files.length === 0 ? (
          <p className="text-sm text-muted-foreground">
            Every file is as it was before the turn.
          </p>
        ) : (
          <ul className="grid max-h-80 gap-1 overflow-y-auto text-sm">
            {files.map((f, i) => (
              <li key={f.path}>
                <label
                  htmlFor={`recover-${i}`}
                  className="flex items-center gap-3 rounded px-1 py-0.5 hover:bg-muted"
                >
                  <Checkbox
                    id={`recover-${i}`}
                    checked={picked.has(f.path)}
                    onCheckedChange={(on) => flip(f.path, on === true)}
                  />
                  <span className="min-w-0 grow truncate font-mono text-xs">
                    {f.path}
                  </span>
                  <span className="w-16 text-xs text-muted-foreground">
                    {f.change}
                  </span>
                  <span className="w-44 text-xs text-muted-foreground">
                    {WHY[f.evidence]}
                  </span>
                </label>
              </li>
            ))}
          </ul>
        )}
        <DialogFooter>
          <Button variant="outline" onClick={onClose}>
            Cancel
          </Button>
          <Button
            disabled={picked.size === 0 || put.isPending}
            onClick={() => put.mutate()}
          >
            Put back {picked.size} {picked.size === 1 ? "file" : "files"}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
