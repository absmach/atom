"use client";

import { CodeEditor } from "@atom/ui/code-editor";
import { codeTheme } from "@atom/ui/code-theme";
import { PostgreSQL, SQLite, sql } from "@codemirror/lang-sql";
import { EditorView, keymap, Prec } from "@uiw/react-codemirror";
import * as React from "react";
import type { Catalog } from "./sql";

/** SQL with the names of the catalog to complete; Ctrl or ⌘ + Enter runs it. */
export function SqlEditor({
  value,
  onChange,
  onRun,
  catalog,
}: {
  value: string;
  onChange: (value: string) => void;
  onRun: () => void;
  catalog: Catalog;
}) {
  // The editor keeps its keys; what they do is as of now.
  const run = React.useRef(onRun);
  React.useEffect(() => {
    run.current = onRun;
  });

  const extensions = React.useMemo(
    () => [
      sql({
        dialect: catalog.dialect === "sqlite" ? SQLite : PostgreSQL,
        schema: Object.fromEntries(
          catalog.items.map((t) => [t.name, t.columns.map((c) => c.name)]),
        ),
        upperCaseKeywords: true,
      }),
      Prec.highest(
        keymap.of([
          {
            key: "Mod-Enter",
            run: () => {
              run.current();
              return true;
            },
          },
        ]),
      ),
      codeTheme,
      EditorView.lineWrapping,
      EditorView.contentAttributes.of({ "aria-label": "SQL" }),
    ],
    [catalog],
  );

  // Lines a whole number of pixels high: what is below starts on one too, or
  // WebKit shows a line of the rows above their header.
  return (
    <div className="min-h-[42px]">
      <CodeEditor
        value={value}
        onChange={onChange}
        extensions={extensions}
        basicSetup={{
          lineNumbers: false,
          foldGutter: false,
          highlightActiveLine: false,
        }}
        className="overflow-hidden rounded-md border bg-card text-sm focus-within:border-ring [&_.cm-content]:py-2.5! [&_.cm-editor]:max-h-[40vh] [&_.cm-editor]:bg-transparent! [&_.cm-editor]:outline-none! [&_.cm-line]:px-3! [&_.cm-scroller]:font-mono [&_.cm-scroller]:leading-5!"
      />
    </div>
  );
}
