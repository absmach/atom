import { CodeEditor } from "@atom/ui/code-editor";
import { codeTheme } from "@atom/ui/code-theme";
import { autocompletion } from "@codemirror/autocomplete";
import { linter } from "@codemirror/lint";
import { EditorView, keymap, Prec } from "@uiw/react-codemirror";
import * as React from "react";
import type { Problem } from "../project";
import { cedar, completer, place, toml } from "./cedar";

const LOOK =
  "h-full min-h-0 text-sm [&_.cm-editor]:h-full [&_.cm-editor]:outline-none! [&_.cm-scroller]:font-mono";

/** Cedar or TOML, as the file's name says. */
const language = (name: string) => (name.endsWith(".toml") ? toml : cedar);

/** Code to read and copy. */
export function CodeView({ name, text }: { name: string; text: string }) {
  const extensions = React.useMemo(
    () => [
      language(name),
      codeTheme,
      EditorView.contentAttributes.of({ "aria-label": name }),
    ],
    [name],
  );
  return (
    <CodeEditor
      value={text}
      readOnly
      height="100%"
      extensions={extensions}
      className={LOOK}
    />
  );
}

/** A file of the project, with its problems where they are. */
export function CodeFile({
  name,
  text,
  names,
  problems,
  goal,
  readOnly,
  onChange,
  onSave,
}: {
  name: string;
  text: string;
  /** What completion offers beside Cedar's own words. */
  names: string[];
  problems: Problem[];
  /** The place to show: another one each time, to go there again. */
  goal: { path: string } | null;
  readOnly?: boolean;
  onChange: (text: string) => void;
  onSave: (text: string) => void;
}) {
  const [view, setView] = React.useState<EditorView | null>(null);
  // The editor keeps its keys; what they do is as of now.
  const save = React.useRef(onSave);
  React.useEffect(() => {
    save.current = onSave;
  });

  const extensions = React.useMemo(() => {
    const code = language(name);
    return [
      code,
      codeTheme,
      autocompletion({ override: code === cedar ? [completer(names)] : [] }),
      linter((v) => {
        const now = v.state.doc.toString();
        return problems.flatMap((p) => {
          const at = p.path ? place(now, p.path) : null;
          const message = [p.message, p.help].filter(Boolean).join("\n");
          return at ? [{ ...at, severity: "error" as const, message }] : [];
        });
      }),
      Prec.highest(
        keymap.of([
          {
            key: "Mod-s",
            preventDefault: true,
            run: (v) => {
              save.current(v.state.doc.toString());
              return true;
            },
          },
        ]),
      ),
      EditorView.contentAttributes.of({ "aria-label": name }),
    ];
  }, [name, names, problems]);

  React.useEffect(() => {
    if (!view || !goal) return;
    const at = place(view.state.doc.toString(), goal.path);
    if (!at) return;
    view.dispatch({
      selection: { anchor: at.from, head: at.to },
      effects: EditorView.scrollIntoView(at.from, { y: "center" }),
    });
  }, [view, goal]);

  return (
    <CodeEditor
      value={text}
      readOnly={readOnly}
      onChange={onChange}
      onCreateEditor={setView}
      height="100%"
      extensions={extensions}
      basicSetup={{ autocompletion: false }}
      className={LOOK}
    />
  );
}
