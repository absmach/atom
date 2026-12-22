import type { Shape } from "@atom/canvas/source";
import { Button } from "@atom/ui/button";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@atom/ui/dropdown-menu";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  ClipboardPaste,
  Copy,
  CopyPlus,
  Group,
  Plus,
  Trash2,
} from "lucide-react";
import * as React from "react";
import { toast } from "sonner";
import { ask, ServerError } from "../server";

type Written = { file: string; undoable: number };
type Out = { text: string } | { refused: string };

/**
 * Write a change made to the file the mark `at` is in: `make` gets what the
 * file says and gives it changed, or why not. Read again and made once more
 * when the file changed between reading and writing it; and only while the
 * mark still finds `picked`, the element's source when it was picked: a
 * change elsewhere may have put another where it was.
 */
export async function writeAt(
  at: string,
  make: (source: string) => Out,
  picked: string | undefined,
): Promise<Written> {
  // Without it, what the mark finds could be another element.
  if (picked === undefined)
    throw new Error("Not written: the element is not read yet. Try again.");
  const { copy } = await import("@atom/canvas/source");
  for (let tries = 2; ; tries--) {
    const { text: before } = await ask<{ text: string }>(
      `/ui/source?at=${encodeURIComponent(at)}`,
    );
    const now = copy(before, at);
    if ("refused" in now || now.text !== picked)
      throw new Error(
        "Not written: the element changed since it was picked. Pick it again.",
      );
    const out = make(before);
    if ("refused" in out) throw new Error(`Not written: ${out.refused}`);
    try {
      return await ask<Written>("/ui/edit", {
        body: { at, before, after: out.text },
      });
    } catch (err) {
      if (tries <= 1 || !(err instanceof ServerError && err.status === 409))
        throw err;
    }
  }
}

/** What was copied: an element's source, to paste after another. */
let copied: { jsx: string; from: string } | null = null;

const PIECES = [
  { piece: "text", label: "Text" },
  { piece: "heading", label: "Heading" },
  { piece: "button", label: "Button" },
  { piece: "box", label: "Box" },
] as const;

const mod = /Mac|iPhone|iPad/.test(globalThis.navigator?.userAgent ?? "")
  ? "⌘"
  : "Ctrl+";

/**
 * What the element is made of and where it stands: copied next to itself,
 * copied to paste elsewhere, put in a box, added to, taken away. Each is a
 * change to the source, undone like the others; what would break the code is
 * refused and says why.
 */
export function Structure({
  at,
  disabled,
  onWritten,
  onGone,
}: {
  at: string;
  /** A change is typed and not saved: that comes first. */
  disabled: boolean;
  onWritten: (undoable: number) => void;
  /** The element is no longer where the mark says. */
  onGone: () => void;
}) {
  const client = useQueryClient();
  const [, setCopied] = React.useState(copied);
  // What the source lets be done, asked before anything is clicked.
  const can = useQuery({
    queryKey: ["ui", "shape", at],
    queryFn: async ({ signal }) => {
      const [{ shape, copy }, { text }] = await Promise.all([
        import("@atom/canvas/source"),
        ask<{ text: string }>(`/ui/source?${new URLSearchParams({ at })}`, {
          signal,
        }),
      ]);
      const why = (op: Shape) => {
        const out = shape(text, at, op);
        return "refused" in out ? out.refused : null;
      };
      const picked = copy(text, at);
      return {
        picked: "refused" in picked ? undefined : picked.text,
        duplicate: why({ kind: "duplicate" }),
        remove: why({ kind: "remove" }),
        group: why({ kind: "group" }),
        after: why({ kind: "insert", where: "after", piece: "text" }),
        inside: why({ kind: "insert", where: "inside", piece: "text" }),
      };
    },
    staleTime: Number.POSITIVE_INFINITY,
  });
  const undo = React.useCallback(async () => {
    try {
      const r = await ask<Written>("/ui/edit/undo", { method: "POST" });
      onWritten(r.undoable);
      client.invalidateQueries({ queryKey: ["ui", "shape", at] });
      toast.success(`Put back ${r.file}`);
    } catch (err) {
      toast.error((err as Error).message);
    }
  }, [onWritten, client, at]);
  const run = useMutation({
    mutationFn: async (op: Shape) => {
      const { shape } = await import("@atom/canvas/source");
      return writeAt(at, (source) => shape(source, at, op), can.data?.picked);
    },
    onSuccess: (r, op) => {
      onWritten(r.undoable);
      // What it is now is what a next change is made to.
      client.invalidateQueries({ queryKey: ["ui", "shape", at] });
      const did = {
        duplicate: "Copied it",
        remove: "Removed it",
        group: "Put it in a box",
        insert: "Added it",
      }[op.kind];
      toast.success(`${did} in ${r.file}`, {
        action: { label: "Undo", onClick: () => undo() },
      });
      // What moved or went is no longer where it was picked.
      if (op.kind === "remove" || op.kind === "group") onGone();
    },
    onError: (err) => toast.error(err.message),
  });
  const take = React.useCallback(async () => {
    const { copy } = await import("@atom/canvas/source");
    const { text } = await ask<{ text: string }>(
      `/ui/source?${new URLSearchParams({ at })}`,
    );
    const out = copy(text, at);
    if ("refused" in out) {
      toast.error(`Not copied: ${out.refused}`);
      return;
    }
    copied = { jsx: out.text, from: at };
    setCopied(copied);
    // Also for the editor, where the browser allows it.
    navigator.clipboard?.writeText(out.text).catch(() => {});
    toast.success("Copied: paste it after another element");
  }, [at]);
  // Nothing is done before what was picked is known.
  const busy = disabled || run.isPending || can.data?.picked === undefined;
  const act = React.useCallback(
    (op: Shape) => {
      if (!busy) run.mutate(op);
    },
    [busy, run],
  );

  // As in drawing programs, while not typing and nothing is selected.
  React.useEffect(() => {
    const down = (ev: KeyboardEvent) => {
      if (ev.defaultPrevented || ev.altKey) return;
      const t = ev.target;
      if (
        t instanceof HTMLElement &&
        t.closest("input, textarea, select, [contenteditable], [role=dialog]")
      )
        return;
      if (!document.getSelection()?.isCollapsed) return;
      const key = ev.key.toLowerCase();
      const withMod = ev.ctrlKey || ev.metaKey;
      const ops: Record<string, () => void> = withMod
        ? {
            d: () => act({ kind: "duplicate" }),
            g: () => act({ kind: "group" }),
            c: () => take(),
            v: () => {
              if (copied)
                act({ kind: "insert", where: "after", jsx: copied.jsx });
            },
          }
        : {
            delete: () => act({ kind: "remove" }),
            backspace: () => act({ kind: "remove" }),
          };
      const op = ops[key];
      if (!op || ev.shiftKey) return;
      ev.preventDefault();
      op();
    };
    window.addEventListener("keydown", down);
    return () => window.removeEventListener("keydown", down);
  }, [act, take]);

  const no = can.data;
  const tip = (what: string, keys: string, why: string | null | undefined) =>
    why ? `Not here: ${why}` : `${what} (${keys})`;
  return (
    <div className="grid gap-1.5">
      <span className="text-muted-foreground">Structure</span>
      <div className="flex flex-wrap gap-1">
        <Button
          size="sm"
          variant="outline"
          disabled={busy || !!no?.duplicate}
          title={tip("A copy right after it", `${mod}D`, no?.duplicate)}
          onClick={() => act({ kind: "duplicate" })}
        >
          <CopyPlus /> Duplicate
        </Button>
        <Button
          size="sm"
          variant="outline"
          disabled={busy || !!no?.group}
          title={tip(
            "Put it in a box of its own, to style and move together",
            `${mod}G`,
            no?.group,
          )}
          onClick={() => act({ kind: "group" })}
        >
          <Group /> Group
        </Button>
        <DropdownMenu>
          <DropdownMenuTrigger asChild>
            <Button
              size="sm"
              variant="outline"
              disabled={busy || (!!no?.after && !!no?.inside)}
              title="Add a new element"
            >
              <Plus /> Insert
            </Button>
          </DropdownMenuTrigger>
          <DropdownMenuContent align="start">
            {(["after", "inside"] as const).map((where, i) => (
              <React.Fragment key={where}>
                {i ? <DropdownMenuSeparator /> : null}
                <DropdownMenuLabel>
                  {where === "after" ? "After it" : "Inside it, last"}
                  {no?.[where] ? (
                    <span className="block text-xs font-normal text-muted-foreground">
                      Not here: {no[where]}
                    </span>
                  ) : null}
                </DropdownMenuLabel>
                {PIECES.map((p) => (
                  <DropdownMenuItem
                    key={p.piece}
                    disabled={!!no?.[where]}
                    onSelect={() =>
                      act({ kind: "insert", where, piece: p.piece })
                    }
                  >
                    {p.label}
                  </DropdownMenuItem>
                ))}
              </React.Fragment>
            ))}
          </DropdownMenuContent>
        </DropdownMenu>
        <Button
          size="sm"
          variant="outline"
          disabled={busy}
          title={`Copy it, to paste after another element (${mod}C)`}
          onClick={take}
        >
          <Copy /> Copy
        </Button>
        {copied && copied.from !== at ? (
          <Button
            size="sm"
            variant="outline"
            disabled={busy || !!no?.after}
            title={tip("Paste what was copied after it", `${mod}V`, no?.after)}
            onClick={() =>
              copied && act({ kind: "insert", where: "after", jsx: copied.jsx })
            }
          >
            <ClipboardPaste /> Paste
          </Button>
        ) : null}
        <Button
          size="sm"
          variant="outline"
          disabled={busy || !!no?.remove}
          title={tip("Remove it", "Delete", no?.remove)}
          onClick={() => act({ kind: "remove" })}
        >
          <Trash2 /> Remove
        </Button>
      </div>
      {disabled ? (
        <span className="text-xs text-muted-foreground">
          Save or cancel the change first.
        </span>
      ) : null}
    </div>
  );
}
