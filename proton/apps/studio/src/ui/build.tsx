import { Button } from "@atom/ui/button";
import {
  Dialog,
  DialogContent,
  DialogHeader,
  DialogTitle,
} from "@atom/ui/dialog";
import { useQuery } from "@tanstack/react-query";
import { ScanEye } from "lucide-react";
import * as React from "react";
import { AskAgent } from "../ask-agent";
import { useWork } from "../data";
import { ask, send } from "../server";
import { problems, type Ui, type Visit } from "./ui";

/** Have an agent write the UI, and a browser check it. */
export function Build({ ui }: { ui: Ui }) {
  const built = !!ui.settings.dev.trim();
  const made = ui.settings.technology || ui.offers.technologies[0][0];
  const good = !!ui.plan && !ui.error && problems(ui).length === 0;
  const wrong = ui.report.some((v) => v.problems.length > 0);
  const [seen, setSeen] = React.useState<Visit | null>(null);
  const check = useWork(
    () => ask<{ problems: number }>("/ui/check", { method: "POST" }),
    ({ problems }) =>
      problems === 0 ? "Every screen is fine" : "The browser found problems",
  );
  const says = !ui.plan
    ? "Plan the screens first."
    : !good
      ? "The rules do not allow the screens as planned: see Screens."
      : built
        ? `Built with ${made}. After a change of the models, the screens or the look, have the agent bring the UI up to date.`
        : `The agent gets ${ui.plan.length} screens, the look, ${made}, the app's API with its own models, and how its work is checked. It writes the code in ui/.`;
  const screens = [
    { id: ui.sign_in, title: "Sign in" },
    ...(ui.plan ?? []).map(({ id, title }) => ({ id, title })),
  ];
  return (
    <div className="mx-auto grid max-w-3xl gap-5 p-6">
      <header>
        <h1 className="text-xl font-semibold tracking-tight">
          Build the app's UI
        </h1>
        <p className="text-sm text-muted-foreground">{says}</p>
      </header>
      <div className="flex flex-wrap items-center gap-2">
        <AskAgent
          task={{ task: "build_ui" }}
          variant={built ? "outline" : "default"}
          disabled={!good}
        >
          {built ? "Update it" : "Build it"}
        </AskAgent>
        {built ? (
          <Button
            size="sm"
            disabled={!good || !!ui.checking || check.isPending}
            title="Open each screen as a person of each role"
            onClick={() => check.mutate()}
          >
            <ScanEye /> Check it in a browser
          </Button>
        ) : null}
        {wrong && !ui.checking ? (
          <AskAgent task={{ task: "fix_ui" }}>Have the agent fix it</AskAgent>
        ) : null}
        {ui.checking ? (
          <output className="text-sm">Checking: {ui.checking}…</output>
        ) : null}
      </div>
      {built ? (
        <ul className="grid gap-2">
          {screens.map((s) => (
            <li key={s.id}>
              <Checked
                title={s.title}
                visits={ui.report.filter((v) => v.screen === s.id)}
                onSee={setSeen}
              />
            </li>
          ))}
        </ul>
      ) : null}
      <Dialog open={!!seen} onOpenChange={() => setSeen(null)}>
        <DialogContent className="sm:max-w-5xl" aria-describedby={undefined}>
          <DialogHeader>
            <DialogTitle>
              What {seen?.person} saw, as {seen?.role}
            </DialogTitle>
          </DialogHeader>
          {seen ? <Picture visit={seen} /> : null}
        </DialogContent>
      </Dialog>
    </div>
  );
}

function Checked({
  title,
  visits,
  onSee,
}: {
  title: string;
  visits: Visit[];
  onSee: (v: Visit) => void;
}) {
  // A visit that opened no page, for want of someone with the role, says why.
  const opened = visits.filter((v) => v.path);
  const n = visits.reduce((all, v) => all + v.problems.length, 0);
  return (
    <div className="grid gap-1 rounded-lg border bg-card p-3 text-sm">
      <div className="flex items-center gap-2">
        <span className="font-medium">{title}</span>
        {n > 0 ? (
          <span className="text-destructive">
            {n} {n === 1 ? "problem" : "problems"}
          </span>
        ) : opened.length > 0 ? (
          <span className="text-emerald-700 dark:text-emerald-400">Fine</span>
        ) : (
          <span className="text-muted-foreground">Not checked</span>
        )}
        <span className="ml-auto flex gap-1">
          {visits
            .filter((v) => v.picture)
            .map((v) => (
              <Button
                key={v.role}
                size="xs"
                variant="outline"
                title={`What ${v.person} saw`}
                onClick={() => onSee(v)}
              >
                {v.role}
              </Button>
            ))}
        </span>
      </div>
      {visits.flatMap((v) => [
        ...v.problems.map((p) => (
          <p key={`${v.role} ${p}`} className="text-destructive">
            {v.role}: {p}
          </p>
        )),
        ...v.notes.map((p) => (
          <p key={`${v.role} ${p}`} className="text-muted-foreground">
            {v.role}: {p}
          </p>
        )),
      ])}
    </div>
  );
}

function Picture({ visit: v }: { visit: Visit }) {
  const { data, error } = useQuery({
    queryKey: ["ui", "picture", v.screen, v.role],
    queryFn: async ({ signal }) => {
      const of = new URLSearchParams({ screen: v.screen, role: v.role });
      const response = await send(`/ui/picture?${of}`, { signal });
      if (!response.ok) throw new Error((await response.json()).error);
      return response.blob();
    },
    gcTime: 0,
  });
  const [url, setUrl] = React.useState<string>();
  React.useEffect(() => {
    if (!data) return;
    const url = URL.createObjectURL(data);
    setUrl(url);
    return () => URL.revokeObjectURL(url);
  }, [data]);
  if (error) return <p className="text-destructive">{error.message}</p>;
  return url ? (
    <img
      src={url}
      alt={`${v.screen} as ${v.role}`}
      className="max-h-[70vh] w-full rounded-md border object-contain"
    />
  ) : null;
}
