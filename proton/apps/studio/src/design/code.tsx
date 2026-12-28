import { CodeEditor } from "@atom/ui/code-editor";
import { codeTheme } from "@atom/ui/code-theme";
import { autocompletion } from "@codemirror/autocomplete";
import { linter } from "@codemirror/lint";
import {
  EditorView,
  type Extension,
  keymap,
  Prec,
} from "@uiw/react-codemirror";
import * as React from "react";
import type { Problem } from "../project";
import { calls, cedar, completer, place, toml } from "./cedar";

const LOOK =
  "h-full min-h-0 text-sm [&_.cm-editor]:h-full [&_.cm-editor]:outline-none! [&_.cm-scroller]:font-mono";

const SCRIPT = /\.[tj]s$/;

/** Cedar, TOML or TypeScript, as the file's name says. The last comes when it
 * is first wanted: most apps have no code. */
function useLanguage(name: string): Extension {
  const [typescript, setTypescript] = React.useState<Extension>([]);
  const script = SCRIPT.test(name);
  React.useEffect(() => {
    if (script)
      import("@codemirror/lang-javascript").then((m) =>
        setTypescript(m.javascript({ typescript: true })),
      );
  }, [script]);
  if (script) return typescript;
  return name.endsWith(".toml") ? toml : cedar;
}

/** Code to read and copy. */
export function CodeView({ name, text }: { name: string; text: string }) {
  const code = useLanguage(name);
  const extensions = React.useMemo(
    () => [
      code,
      codeTheme,
      EditorView.contentAttributes.of({ "aria-label": name }),
    ],
    [name, code],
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
  models,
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
  /** The models, for the code of an operation. */
  models: string[];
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

  const code = useLanguage(name);
  const extensions = React.useMemo(() => {
    const complete = SCRIPT.test(name)
      ? [calls(models)]
      : code === cedar
        ? [completer(names)]
        : [];
    return [
      code,
      codeTheme,
      autocompletion({ override: complete }),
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
  }, [name, code, names, models, problems]);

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
