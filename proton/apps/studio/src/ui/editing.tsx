import { type Files, JsxSource, Stale } from "@atom/canvas/jsx";
import type { AtomCanvas, Element } from "@atom/canvas/react";
import {
  Inspector,
  Toolbar,
  useEditor,
  useEditorState,
} from "@atom/canvas/react-editor";
import type { Kept } from "@atom/canvas/source";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { toast } from "sonner";
import { useAgents } from "../agent-context";
import { Mark } from "../mark";
import { ask, ServerError } from "../server";

/** The app's files, as this Studio's server keeps them. */
const FILES: Files = {
  read: (at) => ask(`/ui/source?${new URLSearchParams({ at })}`),
  write: (body) =>
    ask<Kept>("/ui/edit", { body }).catch((e) => {
      if (e instanceof ServerError && e.status === 409)
        throw new Stale(e.message);
      throw e;
    }),
  theme: (body) => ask<Kept>("/ui/theme", { body }),
  undo: () => ask<Kept>("/ui/edit/undo", { method: "POST" }),
  redo: () => ask<Kept>("/ui/edit/redo", { method: "POST" }),
};
const TAILWIND = new JsxSource(FILES, "classes");
const PLAIN = new JsxSource(FILES, "style");

/** The app's elements changed by hand on `board`, as someone of a role. */
export function useEditing(
  board: AtomCanvas | null,
  tailwind: boolean,
  role: string,
) {
  const client = useQueryClient();
  const agents = useAgents();
  const note = useMutation({
    mutationFn: (n: {
      screen: string;
      element: Element;
      text: string;
      now: boolean;
    }) =>
      ask<{ id: number }>("/ui/notes", {
        body: {
          id: 0,
          screen: n.screen,
          role,
          at: n.element.at,
          selector: n.element.selector,
          shows: n.element.text,
          used: n.element.marks
            .filter((m) => m.at !== n.element.at)
            .slice(0, 4)
            .map(({ name, at }) => ({ name, at })),
          text: n.text,
        },
      }),
    onSuccess: async ({ id }, { now }) => {
      // Not sent, it waits among the notes.
      if (now) await agents.request({ task: "notes", ids: [id] });
      else toast.success("Added to Notes: send it to the agent from there");
      client.invalidateQueries({ queryKey: ["notes"] });
    },
    onError: (e) => toast.error(e.message),
  });
  const editor = useEditor(
    board,
    tailwind ? TAILWIND : PLAIN,
    (screen, element, text, now) => note.mutate({ screen, element, text, now }),
  );
  return { board, editor, state: useEditorState(editor) };
}

export type Editing = ReturnType<typeof useEditing>;

export function Tools({ of: { editor, board } }: { of: Editing }) {
  if (!editor || !board) return null;
  return (
    <Toolbar editor={editor} board={board}>
      <span slot="agent">
        <Mark className="size-full" />
      </span>
    </Toolbar>
  );
}

/** Beside the board: all there is to change of the picked element. */
export function Panel({ of: { editor } }: { of: Editing }) {
  if (!editor) return null;
  return (
    <aside
      aria-label="The element"
      className="w-80 shrink-0 overflow-y-auto border-l bg-card"
    >
      <Inspector editor={editor} />
    </aside>
  );
}
