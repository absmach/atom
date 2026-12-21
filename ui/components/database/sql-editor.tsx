"use client";

import { PostgreSQL, SQLite, sql } from "@codemirror/lang-sql";
import {
  EditorView,
  keymap,
  Prec,
  type ReactCodeMirrorProps,
} from "@uiw/react-codemirror";
import dynamic from "next/dynamic";
import { useTheme } from "next-themes";
import * as React from "react";
import type { Catalog } from "@/lib/database";

const CodeMirror = dynamic<ReactCodeMirrorProps>(
  () => import("@uiw/react-codemirror").then((m) => m.default),
  { ssr: false },
);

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
  const { resolvedTheme } = useTheme();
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
      EditorView.lineWrapping,
      EditorView.contentAttributes.of({ "aria-label": "SQL" }),
    ],
    [catalog],
  );

  return (
    <div className="min-h-[41px]">
      <CodeMirror
        value={value}
        onChange={onChange}
        theme={resolvedTheme === "dark" ? "dark" : "light"}
        extensions={extensions}
        basicSetup={{
          lineNumbers: false,
          foldGutter: false,
          highlightActiveLine: false,
        }}
        className="overflow-hidden rounded-md border bg-card text-sm focus-within:border-ring [&_.cm-content]:py-2.5! [&_.cm-editor]:max-h-[40vh] [&_.cm-editor]:bg-transparent! [&_.cm-editor]:outline-none! [&_.cm-line]:px-3! [&_.cm-scroller]:font-mono"
      />
    </div>
  );
}
