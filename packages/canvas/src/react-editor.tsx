"use client";

import * as React from "react";
import type { AtomCanvasBar } from "./bar";
import "./bar";
import type { AtomCanvas, Mode } from "./board";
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
  hidden,
  children,
}: {
  editor: Editor;
  board: AtomCanvas;
  /** Put away, for as long as nothing is to be changed: a note that is half
   * written goes among the notes, and what is not saved is. */
  hidden?: boolean;
  children?: React.ReactNode;
}) {
  const el = React.useRef<AtomCanvasToolbar>(null);
  React.useEffect(() => {
    const e = el.current;
    e?.connect(editor, board);
    return () => e?.disconnect();
  }, [editor, board]);
  React.useEffect(() => {
    if (!hidden) return;
    (async () => {
      await el.current?.keep();
      await editor.save();
      editor.goto("none");
    })();
  }, [hidden, editor]);
  return (
    <atom-canvas-toolbar ref={el} hidden={hidden}>
      {children}
    </atom-canvas-toolbar>
  );
}

/** At the foot of the board: what is done with it as a whole. */
export function Bar({
  editor,
  board,
  mode,
  modes,
  onMode,
}: {
  editor: Editor;
  board: AtomCanvas;
  mode: Mode;
  /** Those that can be chosen; the same array each time. */
  modes?: Mode[];
  onMode: (mode: Mode) => void;
}) {
  const el = React.useRef<AtomCanvasBar>(null);
  const chosen = React.useRef(onMode);
  chosen.current = onMode;
  React.useEffect(() => {
    const e = el.current;
    e?.connect(editor, board);
    return () => e?.disconnect();
  }, [editor, board]);
  React.useLayoutEffect(() => {
    if (!el.current) return;
    el.current.mode = mode;
    if (modes) el.current.modes = modes;
  }, [mode, modes]);
  React.useEffect(() => {
    const e = el.current;
    const heard = (ev: Event) =>
      chosen.current((ev as CustomEvent<{ mode: Mode }>).detail.mode);
    e?.addEventListener("mode", heard);
    return () => e?.removeEventListener("mode", heard);
  }, []);
  return <atom-canvas-bar ref={el} />;
}

/** All there is to change of the picked element. Its children are the host's
 * own, by their `slot`. */
export function Inspector({
  editor,
  children,
}: {
  editor: Editor;
  children?: React.ReactNode;
}) {
  const el = React.useRef<AtomCanvasInspector>(null);
  React.useEffect(() => {
    const e = el.current;
    e?.connect(editor);
    return () => e?.disconnect();
  }, [editor]);
  return <atom-canvas-inspector ref={el}>{children}</atom-canvas-inspector>;
}

declare module "react" {
  namespace JSX {
    interface IntrinsicElements {
      "atom-canvas-toolbar": React.DetailedHTMLProps<
        React.HTMLAttributes<AtomCanvasToolbar>,
        AtomCanvasToolbar
      >;
      "atom-canvas-bar": React.DetailedHTMLProps<
        React.HTMLAttributes<AtomCanvasBar>,
        AtomCanvasBar
      >;
      "atom-canvas-inspector": React.DetailedHTMLProps<
        React.HTMLAttributes<AtomCanvasInspector>,
        AtomCanvasInspector
      >;
    }
  }
}
