import { Button } from "@atom/ui/button";
import { Checkbox } from "@atom/ui/checkbox";
import { cn } from "@atom/ui/cn";
import { Textarea } from "@atom/ui/textarea";
import { useQuery } from "@tanstack/react-query";
import { FileUp } from "lucide-react";
import * as React from "react";
import { toast } from "sonner";
import { useAgents } from "./agent-context";
import { ask, send } from "./server";

type Answers = { text: string[]; parts: boolean[] };
type Form = {
  steps: string[];
  questions: {
    step: number;
    ask: string;
    example: string;
    required: boolean;
    height: number;
  }[];
  parts: [string, string][];
  answers: Answers;
};

/** What an agent needs to know before it writes an app in an empty folder. */
export function NewApp() {
  const { data, error } = useQuery({
    queryKey: ["new-app"],
    queryFn: ({ signal }) => ask<Form>("/new-app", { signal }),
  });
  if (error)
    return <p className="p-6 text-sm text-destructive">{error.message}</p>;
  return data ? <Questions form={data} /> : null;
}

function Questions({ form }: { form: Form }) {
  const { terminals, chosen, choose, request } = useAgents();
  const [step, setStep] = React.useState(0);
  const [answers, setAnswers] = React.useState(form.answers);
  const [busy, setBusy] = React.useState(false);
  const last = step === form.steps.length - 1;
  const here = form.questions
    .map((q, i) => ({ ...q, i }))
    .filter((q) => q.step === step);
  const ready =
    step === 0
      ? !!chosen
      : here.every((q) => !q.required || answers.text[q.i].trim());

  /** Keep the answers, then go on; after the last, the agent begins. */
  async function go(to: number) {
    setBusy(true);
    try {
      await ask("/new-app", { method: "PUT", body: answers });
      if (to < form.steps.length) setStep(to);
      else await request({ task: "new_app" });
    } catch (e) {
      toast.error((e as Error).message);
    } finally {
      setBusy(false);
    }
  }

  return (
    <form
      className="mx-auto grid max-w-3xl gap-5 p-6"
      onSubmit={(e) => {
        e.preventDefault();
        if (ready) go(step + 1);
      }}
    >
      <header>
        <p className="text-sm text-muted-foreground">
          New app, step {step + 1} of {form.steps.length}
        </p>
        <h1 className="text-xl font-semibold tracking-tight">
          {form.steps[step]}
        </h1>
      </header>
      {step === 0 ? (
        <fieldset className="grid gap-2">
          <legend className="mb-2 text-sm">Which agent builds it?</legend>
          {terminals?.agents.map((a) => (
            <label
              key={a.kind}
              htmlFor={`agent-${a.kind}`}
              className={cn(
                "flex items-center gap-3 rounded-lg border bg-card p-3 text-sm has-checked:border-link",
                a.installed ? "cursor-pointer" : "opacity-60",
              )}
            >
              <input
                id={`agent-${a.kind}`}
                type="radio"
                name="agent"
                disabled={!a.installed}
                checked={a.kind === chosen?.kind}
                onChange={() => choose(a.kind)}
              />
              <span className="font-medium">{a.label}</span>
              {a.installed ? null : (
                <span className="ml-auto text-muted-foreground">
                  Not installed
                </span>
              )}
            </label>
          ))}
        </fieldset>
      ) : null}
      {last ? (
        <fieldset className="grid gap-2 text-sm">
          <legend className="mb-2">
            Which of these does it need? Leave out what you are not sure of.
          </legend>
          {form.parts.map(([name, when], i) => (
            <label
              key={name}
              htmlFor={`part-${i}`}
              className="flex items-center gap-2"
            >
              <Checkbox
                id={`part-${i}`}
                checked={answers.parts[i]}
                onCheckedChange={(on) =>
                  setAnswers({
                    ...answers,
                    parts: answers.parts.with(i, on === true),
                  })
                }
              />
              <span>
                {name}: {when}
              </span>
            </label>
          ))}
        </fieldset>
      ) : null}
      {here.map((q) => (
        <label
          key={q.i}
          htmlFor={`question-${q.i}`}
          className="grid gap-2 text-sm"
        >
          {q.ask}
          <Textarea
            id={`question-${q.i}`}
            placeholder={q.example}
            required={q.required}
            style={{ height: q.height }}
            value={answers.text[q.i]}
            onChange={(e) =>
              setAnswers({
                ...answers,
                text: answers.text.with(q.i, e.target.value),
              })
            }
          />
        </label>
      ))}
      <footer className="flex items-center gap-2">
        {step > 0 ? (
          <Button
            type="button"
            variant="ghost"
            disabled={busy}
            onClick={() => go(step - 1)}
          >
            Back
          </Button>
        ) : null}
        <Button type="submit" disabled={!ready || busy}>
          {last ? "Start the agent" : "Next"}
        </Button>
        {last ? (
          <p className="text-sm text-muted-foreground">
            It asks what is still open and shows its plan before it writes.
          </p>
        ) : null}
      </footer>
      {step === 0 ? <Documents disabled={!chosen} /> : null}
    </form>
  );
}

function Documents({ disabled }: { disabled: boolean }) {
  const { request } = useAgents();
  const [busy, setBusy] = React.useState(false);
  const input = React.useRef<HTMLInputElement>(null);

  async function take(files: File[]) {
    if (files.length === 0) return;
    setBusy(true);
    try {
      const taken = { files: [] as string[], notes: [] as string[] };
      for (const file of files) {
        const response = await send(
          `/new-app/document?name=${encodeURIComponent(file.name)}`,
          { method: "POST", body: file },
        );
        const answer = await response.json();
        if (!response.ok) throw new Error(answer.error);
        taken.files.push(...answer.files);
        taken.notes.push(...answer.notes);
      }
      await request({ task: "from_spec", ...taken });
    } catch (e) {
      toast.error((e as Error).message);
    } finally {
      setBusy(false);
    }
  }

  return (
    <section className="grid justify-items-start gap-2 border-t pt-5 text-sm">
      <h2 className="font-semibold">Or begin from documents</h2>
      <p className="text-muted-foreground">
        A spec, a design or notes, as PDF, Markdown, Word or text. The agent
        reads them, asks only what they leave open, and shows its plan.
      </p>
      <input
        ref={input}
        type="file"
        multiple
        hidden
        accept=".md,.markdown,.txt,.pdf,.docx"
        onChange={(e) => {
          take([...(e.target.files ?? [])]);
          e.target.value = "";
        }}
      />
      <Button
        type="button"
        variant="outline"
        disabled={disabled || busy}
        onClick={() => input.current?.click()}
      >
        <FileUp /> Choose files…
      </Button>
    </section>
  );
}
