"use client";

import * as React from "react";
import type { AtomCanvas } from "./board";
import { Editor, type Options, type State } from "./editor";
import type { AtomCanvasInspector, AtomCanvasToolbar } from "./inspector";
import "./inspector";
import type { Source } from "./source";

export type { Editor, State };

/** What is done by hand on a board, for React: kept as long as the board and
 * the source are the same ones. */
export function useEditor(
  board: AtomCanvas | null,
  source: Source,
  ask?: Options["ask"],
) {
  const [editor, setEditor] = React.useState<Editor | null>(null);
  const asked = React.useRef(ask);
  asked.current = ask;
  const asks = !!ask;
  React.useEffect(() => {
    if (!board) return;
    const made = new Editor(
      board,
      source,
      asks ? { ask: (...of) => asked.current?.(...of) } : {},
    );
    setEditor(made);
    return () => {
      made.close();
      setEditor(null);
    };
  }, [board, source, asks]);
  return editor;
}

export function useEditorState(editor: Editor | null): State | null {
  return React.useSyncExternalStore(
    React.useCallback(
      (changed) => {
        editor?.addEventListener("change", changed);
        return () => editor?.removeEventListener("change", changed);
      },
      [editor],
    ),
    () => editor?.state ?? null,
  );
}

/** Beside the picked element: laid over the board, in the same box. Its
 * children are the product's own mark and word, by their `slot`. */
export function Toolbar({
  editor,
  board,
  children,
}: {
  editor: Editor;
  board: AtomCanvas;
  children?: React.ReactNode;
}) {
  const el = React.useRef<AtomCanvasToolbar>(null);
  React.useEffect(() => {
    const e = el.current;
    e?.connect(editor, board);
    return () => e?.disconnect();
  }, [editor, board]);
  return <atom-canvas-toolbar ref={el}>{children}</atom-canvas-toolbar>;
}

/** All there is to change of the picked element. */
export function Inspector({ editor }: { editor: Editor }) {
  const el = React.useRef<AtomCanvasInspector>(null);
  React.useEffect(() => {
    const e = el.current;
    e?.connect(editor);
    return () => e?.disconnect();
  }, [editor]);
  return <atom-canvas-inspector ref={el} />;
}

declare module "react" {
  namespace JSX {
    interface IntrinsicElements {
      "atom-canvas-toolbar": React.DetailedHTMLProps<
        React.HTMLAttributes<AtomCanvasToolbar>,
        AtomCanvasToolbar
      >;
      "atom-canvas-inspector": React.DetailedHTMLProps<
        React.HTMLAttributes<AtomCanvasInspector>,
        AtomCanvasInspector
      >;
    }
  }
}
