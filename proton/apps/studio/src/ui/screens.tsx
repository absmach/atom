import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
  AlertDialogTrigger,
} from "@atom/ui/alert-dialog";
import { Badge } from "@atom/ui/badge";
import { Button } from "@atom/ui/button";
import { cn } from "@atom/ui/cn";
import { Input } from "@atom/ui/input";
import * as React from "react";
import { SeeTenant } from "./see-tenant";
import { type Found, problems, type Screen, type Ui, useScreens } from "./ui";

const KINDS = { list: "List", detail: "Page", create: "New", edit: "Edit" };
const FIELDS = {
  list: "Columns",
  detail: "What it shows",
  create: "What it asks for",
  edit: "What can be changed",
};

/** `member` is whoever is in the tenant. */
const person = (role: string) => (role === "member" ? "everyone" : role);
const named = (roles: string[]) => roles.map(person).join(", ");
/** What the file names stays visible, so that it can be turned off. */
const orNamed = (could: string[], now: string[]) => [
  ...new Set([...could, ...now]),
];

export function Screens({ ui }: { ui: Ui }) {
  const [open, setOpen] = React.useState<string | null>(null);
  const change = useScreens();
  if (ui.error) return <p className="p-6 text-destructive">{ui.error}</p>;
  if (!ui.plan) return <Start ui={ui} />;
  const plan = ui.plan;
  const screen = plan.find((s) => s.id === open) ?? plan[0];
  const left = ui.suggested.filter((s) => !plan.some((p) => p.id === s.id));
  return (
    <div className="flex h-full flex-col">
      <Top ui={ui} plan={plan} />
      <div className="flex min-h-0 grow">
        <div className="w-80 shrink-0 overflow-y-auto border-r p-2">
          <ul aria-label="Screens">
            {plan.map((s) => (
              <li key={s.id}>
                <button
                  type="button"
                  aria-pressed={s === screen}
                  className="flex w-full items-center gap-2 rounded-md px-3 py-2 text-left hover:bg-muted aria-pressed:bg-tint"
                  onClick={() => setOpen(s.id)}
                >
                  <Line screen={s} />
                  {problems(ui).some((f) => f.screen === s.id) ? (
                    <span
                      role="img"
                      aria-label="Has a problem"
                      className="size-2 rounded-full bg-destructive"
                    />
                  ) : null}
                </button>
              </li>
            ))}
          </ul>
          {left.length > 0 ? (
            <section>
              <h2 className="mt-3 px-3 text-sm font-semibold">Left out</h2>
              <ul>
                {left.map((s) => (
                  <li key={s.id} className="flex items-center gap-2 px-3 py-1">
                    <Line screen={s} />
                    <Button
                      size="sm"
                      variant="outline"
                      disabled={change.isPending}
                      onClick={() =>
                        change.mutate(
                          { do: "add", id: s.id },
                          { onSuccess: () => setOpen(s.id) },
                        )
                      }
                    >
                      Add
                    </Button>
                  </li>
                ))}
              </ul>
            </section>
          ) : null}
        </div>
        {screen ? <Editor key={screen.id} ui={ui} screen={screen} /> : null}
      </div>
    </div>
  );
}

function Line({ screen: s }: { screen: Screen }) {
  return (
    <span className="grid min-w-0 grow">
      <span className="flex items-center gap-2 text-sm">
        <span className="truncate">{s.title}</span>
        <Badge variant="outline">{KINDS[s.kind]}</Badge>
      </span>
      <span className="truncate text-xs text-muted-foreground">
        {named(s.roles)}
      </span>
    </span>
  );
}

/** Nothing is planned: what the plan would be. */
function Start({ ui }: { ui: Ui }) {
  const change = useScreens();
  const n = ui.suggested.length;
  return (
    <div className="mx-auto grid max-w-3xl justify-items-start gap-4 p-6">
      <header>
        <h1 className="text-xl font-semibold tracking-tight">
          Plan the app's screens
        </h1>
        <p className="text-sm text-muted-foreground">
          Proton works out from the models and rules which screens the app
          needs, for whom, and what each may show and offer. You keep, drop and
          change them before anyone writes code.
        </p>
      </header>
      {n === 0 ? (
        <p className="text-sm">
          The rules let no person read a model of the app yet, so it needs no
          screens.
        </p>
      ) : (
        <ul className="grid w-full gap-2 rounded-lg border bg-card p-4">
          {ui.suggested.map((s) => (
            <li key={s.id}>
              <Line screen={s} />
            </li>
          ))}
        </ul>
      )}
      <Button
        disabled={n === 0 || change.isPending}
        onClick={() => change.mutate({ do: "suggest" })}
      >
        Start with {n === 1 ? "this screen" : `these ${n} screens`}
      </Button>
    </div>
  );
}

function Top({ ui, plan }: { ui: Ui; plan: Screen[] }) {
  const change = useScreens();
  const wrong = problems(ui);
  const fixes = wrong.filter((f) => f.fix).length;
  // The missing rule has a place of its own, with a button.
  const general = ui.found.filter(
    (f) => !f.screen && !(ui.blind.length && f.level === "problem"),
  );
  return (
    <div className="grid gap-2 border-b p-3 text-sm">
      <div className="flex flex-wrap items-center gap-2">
        <span className="font-semibold">Who uses it</span>
        {ui.people.map((r) => (
          <Choice
            key={r}
            on={plan.some((s) => s.roles.includes(r))}
            disabled={change.isPending}
            title="Give this role its screens, or none"
            onClick={() => change.mutate({ do: "person", role: r })}
          >
            {person(r)}
          </Choice>
        ))}
        <span
          className={cn(
            "ml-auto",
            wrong.length > 0
              ? "text-destructive"
              : "text-emerald-700 dark:text-emerald-400",
          )}
        >
          {wrong.length > 0
            ? `${wrong.length} ${wrong.length === 1 ? "problem" : "problems"}`
            : `${plan.length} screens, all within the rules`}
        </span>
        {fixes > 0 ? (
          <Button
            size="sm"
            variant="outline"
            disabled={change.isPending}
            title="Take out what the rules do not allow, and ask for what a form needs"
            onClick={() => change.mutate({ do: "fix_all" })}
          >
            {fixes === wrong.length ? "Fix all" : "Fix what can be"}
          </Button>
        ) : null}
        {JSON.stringify(plan) !== JSON.stringify(ui.suggested) ? (
          <AlertDialog>
            <AlertDialogTrigger asChild>
              <Button size="sm" variant="outline">
                Suggest again
              </Button>
            </AlertDialogTrigger>
            <AlertDialogContent>
              <AlertDialogHeader>
                <AlertDialogTitle>Replace all screens?</AlertDialogTitle>
                <AlertDialogDescription>
                  Proton plans them anew from the models and rules. What was
                  changed here is lost.
                </AlertDialogDescription>
              </AlertDialogHeader>
              <AlertDialogFooter>
                <AlertDialogCancel>Cancel</AlertDialogCancel>
                <AlertDialogAction
                  variant="destructive"
                  onClick={() => change.mutate({ do: "suggest" })}
                >
                  Replace all screens
                </AlertDialogAction>
              </AlertDialogFooter>
            </AlertDialogContent>
          </AlertDialog>
        ) : null}
      </div>
      <SeeTenant ui={ui} />
      {general.map((f) => (
        <p key={f.message} className={tint(f)}>
          {f.message}
        </p>
      ))}
    </div>
  );
}

const tint = (f: Found) =>
  f.level === "problem" ? "text-destructive" : "text-muted-foreground";

function Choice({
  on,
  children,
  ...props
}: { on: boolean } & Omit<React.ComponentProps<typeof Button>, "variant">) {
  return (
    <Button
      size="sm"
      variant="outline"
      aria-pressed={on}
      className="aria-pressed:border-link aria-pressed:bg-tint aria-pressed:text-link"
      {...props}
    >
      {children}
    </Button>
  );
}

function Part({
  title,
  children,
}: {
  title: string;
  children: React.ReactNode;
}) {
  return (
    <section className="grid gap-2">
      <h2 className="text-sm font-semibold">{title}</h2>
      {children}
    </section>
  );
}

const Row = ({ children }: { children: React.ReactNode }) => (
  <div className="flex flex-wrap items-center gap-2">{children}</div>
);

/** Everything a screen could have, with what it has turned on. */
function Editor({ ui, screen: s }: { ui: Ui; screen: Screen }) {
  const change = useScreens();
  const [title, setTitle] = React.useState(s.title);
  const could = ui.choices[s.id];
  const { id } = s;
  const busy = change.isPending;
  const actions = orNamed(
    could.actions.map(([a]) => a),
    Object.keys(s.actions),
  );
  const parts = orNamed(could.parts, s.parts);
  return (
    <div className="grid min-w-0 grow content-start gap-6 overflow-y-auto p-5">
      <div className="flex items-center gap-3">
        <Input
          aria-label="Title"
          className="w-80"
          value={title}
          onChange={(e) => setTitle(e.target.value)}
          onBlur={() => {
            if (title.trim() && title !== s.title)
              change.mutate({ do: "title", id, title });
          }}
          onKeyDown={(e) => {
            if (e.key === "Enter") e.currentTarget.blur();
          }}
        />
        <span className="text-sm text-muted-foreground">
          {s.model}, {KINDS[s.kind].toLowerCase()}
        </span>
        <Button
          size="sm"
          variant="outline"
          className="ml-auto"
          title="Plan the app without this screen"
          disabled={busy}
          onClick={() => change.mutate({ do: "remove", id })}
        >
          Leave out
        </Button>
      </div>
      {ui.found
        .filter((f) => f.screen === id)
        .map((f) => (
          <p
            key={f.message}
            className={cn("flex items-center gap-3 text-sm", tint(f))}
          >
            {f.message}
            {f.fix && f.level === "problem" ? (
              <Button
                size="sm"
                variant="outline"
                disabled={busy}
                onClick={() =>
                  change.mutate({ do: "fix", id, message: f.message })
                }
              >
                {f.fix}
              </Button>
            ) : null}
          </p>
        ))}
      <Part title="Who opens it">
        <Row>
          {orNamed(could.roles, s.roles).map((role) => (
            <Choice
              key={role}
              on={s.roles.includes(role)}
              disabled={busy}
              onClick={() => change.mutate({ do: "role", id, role })}
            >
              {person(role)}
            </Choice>
          ))}
        </Row>
      </Part>
      <Part title={FIELDS[s.kind]}>
        <Row>
          {orNamed(
            could.fields.map(([f]) => f),
            s.fields,
          ).map((field) => {
            const on = s.fields.includes(field);
            const must = on && could.required.includes(field);
            return (
              <Choice
                key={field}
                on={on}
                disabled={busy || must}
                title={must ? "No record is made without it" : undefined}
                onClick={() => change.mutate({ do: "field", id, field })}
              >
                {field}
                {s.only[field] ? ` (only ${named(s.only[field])})` : ""}
              </Choice>
            );
          })}
        </Row>
        {Object.entries(s.preset).map(([f, v]) => (
          <p key={f} className="text-sm text-muted-foreground">
            {f} is{" "}
            {v === "caller"
              ? "whoever fills in the form"
              : v === "now"
                ? "the time it is sent"
                : v}
            .
          </p>
        ))}
      </Part>
      {actions.length > 0 ? (
        <Part title="What it offers, to whom">
          {actions.map((action) => {
            const now = s.actions[action] ?? [];
            const who = could.actions.find(([a]) => a === action)?.[1] ?? [];
            return (
              <Row key={action}>
                <span className="w-24 text-sm">{action}</span>
                {orNamed(who, now).map((role) => (
                  <Choice
                    key={role}
                    on={now.includes(role)}
                    disabled={busy}
                    onClick={() =>
                      change.mutate({ do: "action", id, action, role })
                    }
                  >
                    {person(role)}
                  </Choice>
                ))}
              </Row>
            );
          })}
        </Part>
      ) : null}
      {parts.length > 0 ? (
        <Part title="Also lists">
          <Row>
            {parts.map((model) => (
              <Choice
                key={model}
                on={s.parts.includes(model)}
                disabled={busy}
                onClick={() => change.mutate({ do: "part", id, model })}
              >
                {model}
              </Choice>
            ))}
          </Row>
        </Part>
      ) : null}
    </div>
  );
}
