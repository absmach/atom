import { Button } from "@atom/ui/button";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@atom/ui/select";
import { Textarea } from "@atom/ui/textarea";
import { useIsMutating, useMutation } from "@tanstack/react-query";
import { ArrowRight, FileText, Paperclip, X } from "lucide-react";
import * as React from "react";
import { toast } from "sonner";
import { useAgents } from "./agent-context";
import { AppPlan } from "./app-plan";
import { Building } from "./building";
import { Choice, Steps, Waiting } from "./choices";
import { ask, send } from "./server";
import { type NewAppState, type Stage, useKeep, useNewApp } from "./wizard";
import { useWork } from "./work";

/** The stages that ask something, each with its page. */
const PAGES: [Stage, React.ComponentType<{ state: NewAppState }>][] = [
  ["about", About],
  ["questions", Questions],
  ["plan", AppPlan],
];

/** From a sentence or a document to a plan that an agent builds. */
export function NewApp() {
  const { data, error } = useNewApp();
  if (error)
    return <p className="p-6 text-sm text-destructive">{error.message}</p>;
  if (!data) return null;
  const { stage } = data.wizard;
  const at = PAGES.findIndex(([s]) => s === stage);
  const Page = PAGES[at]?.[1];
  return (
    <div className="mx-auto grid max-w-2xl gap-6 p-6 pb-16">
      <Steps
        steps={["Describe", "Decide", "Agree", "Build"]}
        at={Page ? at + 1 : 4}
      />
      {Page ? <Page key={stage} state={data} /> : <Building state={data} />}
    </div>
  );
}

const EXAMPLES = [
  "A help desk where customers open tickets and our support team answers them",
  "Bookings for a chain of gyms: members book classes, trainers run them",
  "A place for a company's teams to share notes, some of them private",
];

const DOCUMENT = ["new-app", "document"];

function About({ state }: { state: NewAppState }) {
  const { chosen } = useAgents();
  const { files, notes } = state.wizard;
  const [about, setAbout] = React.useState(state.wizard.about);
  const keep = useKeep();
  const input = React.useRef<HTMLInputElement>(null);
  const body = (stage: Stage) => ({
    stage,
    about,
    questions: state.wizard.questions,
  });
  const go = useMutation({
    mutationFn: async () => {
      await keep("/new-app", { method: "PUT", body: body("about") });
      await keep("/new-app/questions", { body: { agent: chosen?.kind } });
    },
    onError: (e) => toast.error(e.message),
  });
  const take = useMutation({
    mutationKey: DOCUMENT,
    mutationFn: async (files: File[]) => {
      await keep("/new-app", { method: "PUT", body: body("about") });
      for (const file of files) {
        const path = `/new-app/document?name=${encodeURIComponent(file.name)}`;
        const answer = await send(path, { method: "POST", body: file });
        if (!answer.ok) throw new Error((await answer.json()).error);
      }
      await keep("/new-app", {});
    },
    onError: (e) => toast.error(e.message),
  });
  const forget = useMutation({
    mutationKey: DOCUMENT,
    mutationFn: (name: string) =>
      keep(`/new-app/document?name=${encodeURIComponent(name)}`, {
        method: "DELETE",
      }),
    onError: (e) => toast.error(e.message),
  });
  // The text of a PDF or Word file is not a document of the person's.
  const documents = files.filter((f) => !f.startsWith(".proton/spec/text/"));
  // The agent reads them once it is asked. Also one that was begun before the
  // person went to another tab and came back.
  const reading = useIsMutating({ mutationKey: DOCUMENT }) > 0;
  const ready =
    !!chosen && !reading && (!!about.trim() || documents.length > 0);
  if (go.isPending)
    return (
      <Waiting
        title="Reading what you want"
        says="Next come a few questions about what is still open."
      />
    );
  return (
    <form
      className="grid gap-4"
      onSubmit={(e) => {
        e.preventDefault();
        if (ready) go.mutate();
      }}
      onDragOver={(e) => e.preventDefault()}
      onDrop={(e) => {
        e.preventDefault();
        take.mutate([...e.dataTransfer.files]);
      }}
    >
      <h1 className="text-2xl font-semibold tracking-tight">
        What do you want to build?
      </h1>
      <div className="grid gap-2 rounded-xl border bg-card p-3 focus-within:border-link">
        <Textarea
          autoFocus
          aria-label="What do you want to build?"
          placeholder="Say it in a sentence or two: what the app is for, and who uses it."
          className="min-h-28 resize-none border-0 bg-transparent p-1 shadow-none focus-visible:ring-0 dark:bg-transparent"
          value={about}
          onChange={(e) => setAbout(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter" && (e.ctrlKey || e.metaKey) && ready)
              go.mutate();
          }}
        />
        {documents.length ? (
          <ul className="flex flex-wrap gap-2">
            {documents.map((f) => {
              const name = f.slice(f.lastIndexOf("/") + 1);
              return (
                <li
                  key={f}
                  className="flex items-center gap-1 rounded-md bg-tint py-0.5 pl-2 text-sm text-link"
                >
                  <FileText className="size-4" /> {name}
                  <Button
                    type="button"
                    size="icon-xs"
                    variant="ghost"
                    aria-label={`Leave out ${name}`}
                    onClick={() => forget.mutate(name)}
                  >
                    <X />
                  </Button>
                </li>
              );
            })}
          </ul>
        ) : null}
        <div className="flex items-center gap-2">
          <input
            ref={input}
            type="file"
            multiple
            hidden
            accept=".md,.markdown,.txt,.pdf,.docx"
            onChange={(e) => {
              take.mutate([...(e.target.files ?? [])]);
              e.target.value = "";
            }}
          />
          <Button
            type="button"
            size="sm"
            variant="ghost"
            disabled={reading}
            onClick={() => input.current?.click()}
          >
            <Paperclip /> Add a spec or notes
          </Button>
          <span className="grow" />
          <AgentChoice />
          <Button type="submit" size="sm" disabled={!ready}>
            Continue <ArrowRight />
          </Button>
        </div>
      </div>
      {notes.map((n) => (
        <p key={n} className="text-sm text-amber-700 dark:text-amber-400">
          {n}
        </p>
      ))}
      {about || documents.length ? null : (
        <div className="grid justify-items-start gap-2 text-sm">
          <p className="text-muted-foreground">For example:</p>
          {EXAMPLES.map((e) => (
            <button
              key={e}
              type="button"
              className="rounded-lg border bg-card px-3 py-2 text-left hover:border-link"
              onClick={() => setAbout(e)}
            >
              {e}
            </button>
          ))}
          <Example />
        </div>
      )}
    </form>
  );
}

/** An app to look around in, for whoever has nothing to describe yet. */
function Example() {
  const make = useWork(() => ask("/new-app/example", { method: "POST" }));
  return (
    <p className="mt-4 text-muted-foreground">
      Only looking around?{" "}
      <Button
        type="button"
        size="sm"
        variant="outline"
        disabled={make.isPending}
        onClick={() => make.mutate(undefined)}
      >
        {make.isPending ? "Making it…" : "Start from an example"}
      </Button>
    </p>
  );
}

/** Which agent drafts and builds: chosen already, and to change here. */
function AgentChoice() {
  const { terminals, installed, chosen, choose } = useAgents();
  if (!terminals) return null;
  if (!chosen)
    return (
      <span className="text-sm text-destructive">
        Install {terminals.agents.map((a) => a.label).join(", ")} first
      </span>
    );
  return (
    <Select value={chosen.kind} onValueChange={choose}>
      <SelectTrigger size="sm" aria-label="Agent">
        <SelectValue />
      </SelectTrigger>
      <SelectContent>
        {installed.map((a) => (
          <SelectItem key={a.kind} value={a.kind}>
            {a.label}
          </SelectItem>
        ))}
      </SelectContent>
    </Select>
  );
}

function Questions({ state }: { state: NewAppState }) {
  const { chosen } = useAgents();
  const { about } = state.wizard;
  const [questions, setQuestions] = React.useState(state.wizard.questions);
  const keep = useKeep();
  const back = () =>
    keep("/new-app", {
      method: "PUT",
      body: { stage: "about", about, questions },
    });
  const go = useMutation({
    mutationFn: async () => {
      await keep("/new-app", {
        method: "PUT",
        body: { stage: "questions", about, questions },
      });
      await keep("/new-app/plan", { body: { agent: chosen?.kind } });
    },
  });
  if (go.isPending)
    return (
      <Waiting
        title="Drafting the plan"
        says="Records, roles, rules and what must never happen, for you to read and correct. This takes up to a minute or two."
      />
    );
  return (
    <form
      className="grid gap-6"
      onSubmit={(e) => {
        e.preventDefault();
        go.mutate();
      }}
    >
      <header className="grid gap-1">
        <h1 className="text-2xl font-semibold tracking-tight">
          A few things to decide
        </h1>
        <p className="text-sm text-muted-foreground">
          Pick what fits, or say it in your own words. What you skip is decided
          for you, and you see it in the plan.
        </p>
        {state.why ? (
          <p className="text-sm text-amber-700 dark:text-amber-400">
            These are Proton's own questions: {state.why}
          </p>
        ) : null}
      </header>
      {questions.map((q, i) => (
        <Choice
          key={q.question}
          title={q.question}
          options={q.options}
          picked={q.picked}
          said={q.said}
          onChange={(change) =>
            setQuestions(questions.with(i, { ...q, ...change }))
          }
        />
      ))}
      {go.error ? (
        <div className="grid justify-items-start gap-2 rounded-lg border border-destructive/40 p-3 text-sm">
          <p>The plan was not drafted: {go.error.message}</p>
          <Button
            type="button"
            size="sm"
            variant="outline"
            onClick={() =>
              keep("/new-app", {
                method: "PUT",
                body: {
                  stage: "plan",
                  about,
                  questions,
                  plan: {
                    ...state.plan,
                    text: state.plan.text.with(0, state.plan.text[0] || about),
                  },
                },
              })
            }
          >
            Write it myself
          </Button>
        </div>
      ) : null}
      <footer className="flex gap-2">
        <Button type="button" variant="ghost" onClick={back}>
          Back
        </Button>
        <Button type="submit" disabled={!chosen}>
          {go.error ? "Try again" : "Draft the plan"} <ArrowRight />
        </Button>
      </footer>
    </form>
  );
}
