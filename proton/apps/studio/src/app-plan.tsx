import { Button } from "@atom/ui/button";
import { Textarea } from "@atom/ui/textarea";
import { useMutation } from "@tanstack/react-query";
import { Hammer } from "lucide-react";
import * as React from "react";
import { toast } from "sonner";
import { useAgents } from "./agent-context";
import { Choice, Waiting } from "./choices";
import { type NewAppState, type Stage, useKeep } from "./wizard";

/** The plan to read, correct and agree to. */
export function AppPlan({ state }: { state: NewAppState }) {
  const { chosen, request } = useAgents();
  const { about, questions } = state.wizard;
  const [plan, setPlan] = React.useState(state.plan);
  const [change, setChange] = React.useState("");
  const keep = useKeep();
  const save = (stage: Stage) =>
    keep("/new-app", {
      method: "PUT",
      body: { stage, about, questions, plan },
    });
  const again = useMutation({
    mutationFn: async () => {
      await save("plan");
      return keep("/new-app/plan", { body: { agent: chosen?.kind, change } });
    },
    onSuccess: (now) => {
      setPlan(now.plan);
      setChange("");
    },
    onError: (e) => toast.error(e.message),
  });
  const build = useMutation({
    mutationFn: async () => {
      await save("plan");
      if (await request({ task: "new_app" })) await save("building");
    },
    onError: (e) => toast.error(e.message),
  });
  if (again.isPending)
    return <Waiting title="Changing the plan" says={change} />;
  const ready = plan.text.slice(0, 3).every((t) => t.trim());
  return (
    <div className="grid gap-5">
      <header className="grid gap-1">
        <h1 className="text-2xl font-semibold tracking-tight">
          Is this the app?
        </h1>
        <p className="text-sm text-muted-foreground">
          Click into any part to correct it. This is what gets built.
        </p>
      </header>
      <div className="divide-y rounded-xl border bg-card">
        {state.sections.map((s, i) => (
          <label key={s.label} htmlFor={`plan-${i}`} className="grid gap-1 p-4">
            <span className="text-sm font-semibold">{s.label}</span>
            <Textarea
              id={`plan-${i}`}
              placeholder={s.hint}
              className="-mx-2 field-sizing-content min-h-0 w-[calc(100%+1rem)] resize-none border-transparent bg-transparent px-2 py-1 text-sm leading-relaxed shadow-none hover:border-border dark:bg-transparent"
              value={plan.text[i]}
              onChange={(e) =>
                setPlan({ ...plan, text: plan.text.with(i, e.target.value) })
              }
            />
          </label>
        ))}
        <div className="grid gap-2 p-4">
          <Choice
            title="Also in the app"
            options={state.parts.map(([name]) => name)}
            hints={state.parts.map(([, when]) => when)}
            picked={state.parts
              .map(([name]) => name)
              .filter((_, i) => plan.parts[i])}
            onChange={({ picked }) =>
              setPlan({
                ...plan,
                parts: state.parts.map(([name]) => !!picked?.includes(name)),
              })
            }
          />
        </div>
      </div>
      <form
        className="flex items-end gap-2"
        onSubmit={(e) => {
          e.preventDefault();
          again.mutate();
        }}
      >
        <Textarea
          aria-label="What to change"
          placeholder="Or say what to change, and it is drafted again"
          className="field-sizing-content min-h-9 resize-none bg-card"
          value={change}
          onChange={(e) => setChange(e.target.value)}
        />
        <Button
          type="submit"
          variant="outline"
          disabled={!change.trim() || !chosen}
        >
          Change it
        </Button>
      </form>
      <footer className="sticky bottom-0 -mx-2 flex flex-wrap items-center gap-2 border-t bg-background px-2 py-3">
        <Button variant="ghost" onClick={() => save("questions")}>
          Back
        </Button>
        <Button
          disabled={!ready || !chosen || build.isPending}
          onClick={() => build.mutate()}
        >
          <Hammer /> Build it
        </Button>
        <p className="text-sm text-muted-foreground">
          {chosen?.label ?? "The agent"} writes the files in this folder without
          asking for each.
        </p>
      </footer>
    </div>
  );
}
