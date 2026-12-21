"use client";

import { json, jsonParseLinter } from "@codemirror/lang-json";
import { linter } from "@codemirror/lint";
import { EditorView } from "@uiw/react-codemirror";
import { cn } from "./cn";
import { CodeEditor } from "./code-editor";
import { codeTheme } from "./code-theme";

const VIEW_EXTENSIONS = [json(), codeTheme, EditorView.lineWrapping];
const EDIT_EXTENSIONS = [
  json(),
  codeTheme,
  linter(jsonParseLinter()),
  EditorView.lineWrapping,
];

type JsonEditorProps = {
  value: string;
  onChange?: (value: string) => void;
  className?: string;
};

export function JsonEditor({ value, onChange, className }: JsonEditorProps) {
  const isEdit = Boolean(onChange);

  return (
    <CodeEditor
      value={value}
      onChange={onChange}
      editable={isEdit}
      readOnly={!isEdit}
      extensions={isEdit ? EDIT_EXTENSIONS : VIEW_EXTENSIONS}
      basicSetup={{
        foldGutter: true,
        lineNumbers: true,
        highlightActiveLine: false,
        highlightActiveLineGutter: false,
      }}
      className={cn(
        "max-w-full overflow-hidden rounded-md border bg-card text-xs",
        "[&_.cm-content]:max-w-full [&_.cm-gutters]:border-r [&_.cm-line]:break-words [&_.cm-scroller]:font-mono",
        "[&_.cm-editor]:min-h-36",
        className,
      )}
    />
  );
}
