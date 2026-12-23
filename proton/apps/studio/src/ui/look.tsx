import { Button } from "@atom/ui/button";
import { Input } from "@atom/ui/input";
import { Link, useNavigation } from "@atom/ui/navigation";
import { Textarea } from "@atom/ui/textarea";
import { useMutation } from "@tanstack/react-query";
import { LoaderCircle, Sparkles } from "lucide-react";
import * as React from "react";
import { toast } from "sonner";
import { useAgents } from "../agent-context";
import { Choice } from "../choices";
import { ask } from "../server";
import { useWork } from "../work";
import { Cards, Palettes } from "./looks";
import { Making } from "./making";
import { leftOut, planned, ScreenList } from "./screen-list";
import { SeeTenant } from "./see-tenant";
import { inks, sketch } from "./sketches";
import { named, useTheme } from "./theme";
import { turn } from "./turn";
import { built, problems, type Settings, type Ui } from "./ui";

/** A few choices about how the app looks, and then an agent makes it. */
export function Look({ ui }: { ui: Ui }) {
  const { offers, ideas } = ui;
  const { chosen, request } = useAgents();
  // Chosen here and on its way to the file.
  const [mine, setMine] = React.useState<Partial<Settings>>({});
  const [file, setFile] = React.useState(ui.settings);
  if (file !== ui.settings) {
    setFile(ui.settings);
    setMine({});
  }
  const s = { ...ui.settings, ...mine };
  const write = useWork((change: Partial<Settings>) =>
    ask("/ui", { method: "PUT", body: change }),
  );
  const save = (change: Partial<Settings>) => {
    setMine((mine) => ({ ...mine, ...change }));
    // Said by `useWork`; what the file has is shown again.
    turn
      .add(Object.keys(change), () => write.mutateAsync(change))
      .catch(() => setMine({}));
  };
  const [questions, setQuestions] = React.useState(ideas.questions);
  const [asked, setAsked] = React.useState(ideas.asked);
  if (asked !== ideas.asked) {
    setAsked(ideas.asked);
    setQuestions(ideas.questions);
  }
  const suggest = useWork((agent: string) =>
    ask("/ui/ideas", { body: { agent } }),
  );
  const make = useMutation({
    mutationFn: async () => {
      await turn.kept();
      await ask("/ui/ideas", { method: "PUT", body: { questions } });
      await request({ task: "build_ui" });
    },
    onError: (e) => toast.error(e.message),
  });
  // Studio says when it is made, and runs it.
  const { navigate } = useNavigation();
  const { making, made } = ideas;
  const was = React.useRef(making);
  const show = React.useEffectEvent(() => navigate("/ui?view=canvas"));
  // biome-ignore lint/correctness/useExhaustiveDependencies: an effect event is never one
  React.useEffect(() => {
    if (was.current && !making && made) show();
    was.current = making;
  }, [making, made]);
  const [listed, setListed] = React.useState(false);
  const broken = ui.settings_error ?? ui.error;
  if (broken) return <p className="p-6 text-sm text-destructive">{broken}</p>;
  if (ideas.making) return <Making ui={ui} />;
  const again = built(ui);
  const left = leftOut(ui).length;
  const none = !planned(ui).length;
  // The rest is mended when the UI is made.
  const stuck = problems(ui).filter((f) => !f.fix && !ui.blind.length);
  return (
    <div className="mx-auto grid max-w-3xl gap-8 p-6 pb-0" style={inks(s)}>
      <header className="grid gap-1">
        <h1 className="text-2xl font-semibold tracking-tight">
          {again ? "Remake the UI" : "How should it look?"}
        </h1>
        {again ? <Again /> : null}
        <p className="text-sm text-muted-foreground">
          Pick what you like and skip the rest. The agent makes{" "}
          <button
            type="button"
            aria-expanded={listed}
            title="Which they are, and which to leave out"
            className="text-link underline underline-offset-2"
            onClick={() => setListed(!listed)}
          >
            {planned(ui).length} screens
          </button>
          {left ? ` (${left} left out)` : ""} that show each role what the rules
          let it see, and they open on the canvas.
        </p>
        {listed ? (
          <div className="mt-2 max-h-96 overflow-y-auto rounded-lg border bg-card p-3">
            <ScreenList ui={ui} choose />
          </div>
        ) : null}
      </header>
      <SeeTenant ui={ui} />
      {suggest.isPending ? (
        <output className="flex items-center gap-2 text-sm text-muted-foreground">
          <LoaderCircle className="size-4 animate-spin text-link" />
          Thinking of questions and colors for this app. You can go on
          meanwhile.
        </output>
      ) : chosen && !ideas.asked && ui.suggested.length ? (
        <div className="flex flex-wrap items-center gap-3">
          <Button
            size="sm"
            variant="outline"
            onClick={() => suggest.mutate(chosen.kind)}
          >
            <Sparkles /> Suggest ideas
          </Button>
          <p className="text-sm text-muted-foreground">
            {`${chosen.label} gets the description of the app and the names of its screens, and answers with a few questions and colors.`}
          </p>
        </div>
      ) : null}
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
      <Part title="Colors">
        <Palettes
          own={ideas.palettes}
          all={offers.palettes}
          color={s.color}
          background={s.background}
          onPick={(p) =>
            save({
              color: p?.colors.primary ?? "",
              accent: p?.colors.accent ?? "",
              background: p?.colors.background ?? "",
              text: p?.colors.text ?? "",
            })
          }
        />
      </Part>
      <Part title="Layout">
        <Cards
          label="Layout"
          of={offers.layouts}
          few={6}
          value={s.layout}
          picture={sketch.layout}
          onPick={(layout) => save({ layout })}
        />
      </Part>
      <Part title="Feel">
        <Cards
          label="Feel"
          of={offers.styles}
          value={s.style}
          picture={sketch.feel}
          onPick={(style) => save({ style })}
        />
      </Part>
      <Part title="Type">
        <Cards
          label="Type"
          of={offers.fonts.map((f) => [f.label, fontsOf(f)])}
          few={6}
          value={s.font}
          picture={(label) =>
            sketch.type(offers.fonts.find((f) => f.label === label))
          }
          onPick={(font) => save({ font })}
        />
      </Part>
      <Part title="Mostly used on">
        <Cards
          label="Mostly used on"
          of={offers.devices.map((d) => [d, "It has to work on both"])}
          value={s.device || offers.devices[0]}
          picture={sketch.device}
          onPick={(device) => device && save({ device })}
        />
      </Part>
      <details className="grid gap-4">
        <summary className="cursor-pointer text-sm font-medium">
          Technology and notes
        </summary>
        <div className="mt-4 grid gap-4">
          <Cards
            label="Built with"
            of={offers.technologies}
            value={s.technology || offers.technologies[0][0]}
            onPick={(technology) => technology && save({ technology })}
          />
          <Typed
            label="Something else to build it with"
            placeholder="Something else: a framework, a language…"
            value={
              offers.technologies.some(([t]) => t === s.technology)
                ? ""
                : s.technology
            }
            onSave={(technology) => technology && save({ technology })}
          />
          <Typed
            label="Notes for the agent"
            placeholder="Anything else: a site to look like, words to use, a logo…"
            long
            value={s.notes}
            onSave={(notes) => save({ notes })}
          />
        </div>
      </details>
      <footer className="sticky bottom-0 -mx-2 flex flex-wrap items-center gap-3 border-t bg-background px-2 py-3">
        <Button
          disabled={
            !chosen ||
            make.isPending ||
            none ||
            !!ui.blind.length ||
            !!stuck.length
          }
          onClick={() => make.mutate()}
        >
          <Sparkles /> {again ? "Make it again with this" : "Make the UI"}
        </Button>
        <p className="text-sm text-muted-foreground">
          {stuck.length
            ? stuck[0].message
            : ui.blind.length
              ? "One rule is missing first: see above."
              : none
                ? "Every screen is left out: take one first, above."
                : `${chosen?.label ?? "An agent"} writes the code in ui/.`}
        </p>
      </footer>
    </div>
  );
}

/** What it means to have the UI made once more, and the way to less. */
function Again() {
  const { data } = useTheme();
  return (
    <div className="mb-2 grid gap-1 text-sm">
      <p>
        The agent goes over every screen again. To change only colors, sizes or
        fonts, use{" "}
        <Link
          href="/ui?view=canvas&panel=theme"
          className="text-link underline underline-offset-2"
        >
          Theme on the canvas
        </Link>
        .
      </p>
      {data?.file && !named(data) ? (
        <p className="text-muted-foreground">
          The colors below are those chosen before: what was changed in Theme
          since is not among them.
        </p>
      ) : null}
    </div>
  );
}

const fontsOf = (f: { heading: string; body: string }) =>
  f.heading === f.body ? f.heading : `${f.heading} and ${f.body}`;

function Part({
  title,
  children,
}: {
  title: string;
  children: React.ReactNode;
}) {
  return (
    <section className="grid gap-2.5">
      <h2 className="font-medium">{title}</h2>
      {children}
    </section>
  );
}

/** Typed text, saved when it is left. What another program writes meanwhile
 * is shown, unless someone is typing. */
function Typed({
  label,
  placeholder,
  long,
  value,
  onSave,
}: {
  label: string;
  placeholder: string;
  long?: boolean;
  value: string;
  onSave: (value: string) => void;
}) {
  const [typed, setTyped] = React.useState<string | null>(null);
  const props = {
    "aria-label": label,
    placeholder,
    value: typed ?? value,
    onChange: (e: { target: { value: string } }) => setTyped(e.target.value),
    onBlur: () => {
      if (typed !== null && typed.trim() !== value) onSave(typed.trim());
      setTyped(null);
    },
  };
  return long ? (
    <Textarea className="min-h-24 bg-card" {...props} />
  ) : (
    <Input
      className="bg-card"
      {...props}
      onKeyDown={(e) => {
        if (e.key === "Enter") e.currentTarget.blur();
      }}
    />
  );
}
