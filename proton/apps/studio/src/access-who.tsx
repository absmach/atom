import { Input } from "@atom/ui/input";
import { Link } from "@atom/ui/navigation";
import * as React from "react";
import {
  Failure,
  type Finding,
  type Matrix,
  type May,
  useRules,
} from "./access-rules";
import { type Status, StatusIcon } from "./status";
import { useFinds } from "./ui/find";

/** Who may do what with the app's own models, in words. */
export function Who() {
  const { data, error } = useRules<Matrix>("matrix");
  const [sought, setSought] = React.useState("");
  const input = useFinds();
  if (error) return <Failure error={error} />;
  if (!data)
    return (
      <p className="animate-wait text-sm text-muted-foreground">
        Reading the rules…
      </p>
    );
  const said = found(data.said, sought, data.roles);
  return (
    <div className="mx-auto grid max-w-5xl gap-5">
      <header className="flex flex-wrap items-center gap-x-6 gap-y-2">
        <h1 className="grow text-xl font-semibold tracking-tight">
          Who may do what
        </h1>
        <Holds />
        <p className="basis-full text-sm text-muted-foreground">
          What people may do themselves. Devices, services and what only the
          code of an{" "}
          <Link href="/?view=operations" className="text-link hover:underline">
            operation
          </Link>{" "}
          may do are in{" "}
          <Link href="/access?view=roles" className="text-link hover:underline">
            every role and field
          </Link>
          .
        </p>
        <div className="flex basis-full items-center gap-3">
          <Input
            ref={input}
            type="search"
            title="Ctrl+F or /"
            aria-label="Find a model, role or action"
            placeholder="Find a model, role or action"
            className="h-8 w-64"
            value={sought}
            onChange={(e) => setSought(e.target.value)}
          />
          {sought.trim() ? (
            <output className="text-sm text-muted-foreground">
              {said.length
                ? `${said.length} of ${data.said.length} models`
                : "None is like that"}
            </output>
          ) : null}
        </div>
      </header>
      <div className="grid items-start gap-4 md:grid-cols-2">
        {columns(said).map((cards, side) => (
          // Narrow, there is one column, in the models' own order.
          <div
            key={side === 0 ? "left" : "right"}
            className="contents md:grid md:gap-4"
          >
            {cards.map(({ at, of }) => (
              <Card key={of.model} of={of} at={at} />
            ))}
          </div>
        ))}
      </div>
    </div>
  );
}

type Said = Matrix["said"][number];

/** Whose rules hold for every role but those they except. */
const EVERYONE = "Everyone";

/** What has every word of `sought` in it: a model by its name, with all its
 * rules, or else those of its rules where the rest is a role or an action.
 * What everyone may do is found by each of the `roles` that may do it too.
 * Conditions are left out, as they name other models. */
export function found(said: Said[], sought: string, roles: string[]): Said[] {
  const words = sought.toLowerCase().split(/\s+/).filter(Boolean);
  if (!words.length) return said;
  return said.flatMap(({ model, who }) => {
    const left = words.filter((w) => !model.toLowerCase().includes(w));
    if (!left.length) return { model, who };
    const has = (role: string, { actions, except }: May) => {
      const too = roles.filter((r) => !except.includes(r));
      const whose = role === EVERYONE ? [role, ...too] : [role];
      return whose.some((r) => {
        const text = [r, ...actions].join("\n").toLowerCase();
        return left.every((w) => text.includes(w));
      });
    };
    const rules = who
      .map(([role, may]): Said["who"][number] => [
        role,
        may.filter((m) => has(role, m)),
      ])
      .filter(([, may]) => may.length);
    return rules.length ? { model, who: rules } : [];
  });
}

/** The models in two columns that end about as low, each in the one that is
 * shorter so far: side by side in rows, a short one would leave a gap. Told
 * from the rules, not from the page, so that none moves when a rule is opened. */
export function columns(said: Said[]) {
  const all = [0, 1].map(() => ({
    lines: 0,
    cards: [] as { at: number; of: Said }[],
  }));
  said.forEach((of, at) => {
    const [left, right] = all;
    const to = right.lines < left.lines ? right : left;
    to.cards.push({ at, of });
    to.lines += lines(of);
  });
  return all.map((c) => c.cards);
}

/** How many letters of a rule fit in a line of a column, about. */
const LINE = 56;

/** How many lines a model takes, about: its name and the space around it, and
 * its rules as they are before one is opened. */
function lines({ who }: Said) {
  const rules = who.flatMap(([, may]) => may);
  const each = rules.map(({ when, actions, except }) => {
    const shown = when && when.length <= SHORT ? when.length : 0;
    const said = [...actions, ...except].join(", ");
    return Math.ceil((said.length + shown) / LINE);
  });
  return 3 + each.reduce((all, n) => all + n, 0);
}

function Card({ of: { model, who }, at }: { of: Said; at: number }) {
  return (
    <section
      aria-label={model}
      style={{ order: at }}
      className="grid gap-3 rounded-xl border bg-card p-4 shadow-card"
    >
      <h2 className="font-semibold">{model}</h2>
      {who.length ? null : (
        <p className="text-sm text-muted-foreground">
          Nobody may do anything with it yet.
        </p>
      )}
      <dl className="grid grid-cols-[auto_1fr] items-baseline gap-x-4 gap-y-2.5 text-sm">
        {who.map(([role, may]) => (
          <div key={role} className="contents">
            <dt className="font-medium text-link">{role}</dt>
            <dd className="grid gap-1">
              {may.map((m) => (
                <Rule key={`${m.when} ${m.except}`} {...m} />
              ))}
            </dd>
          </div>
        ))}
      </dl>
    </section>
  );
}

/** As long as a condition may be, in letters, to be read in passing. */
const SHORT = 80;

function Rule({ when, actions, except }: May) {
  const may = (
    <>
      {actions.join(", ")}
      {except.length ? (
        <span className="text-muted-foreground">
          {" "}
          except {except.join(", ")}
        </span>
      ) : null}
    </>
  );
  if (!when) return <p>{may}</p>;
  const where = <span className="text-muted-foreground">where {when}</span>;
  if (when.length <= SHORT)
    return (
      <p>
        {may} {where}
      </p>
    );
  return (
    <details>
      <summary className="cursor-pointer">
        {may} <span className="text-muted-foreground">in some cases</span>
      </summary>
      <p className="mt-1 border-l pl-3">{where}</p>
    </details>
  );
}

/** Whether all of it holds, with the way to what does not. */
function Holds() {
  const checks = useRules<{ findings: Finding[] }>("checks").data?.findings;
  const tests = useRules<{ ok?: boolean[] }>("tests").data?.ok;
  const are = (status: Finding["status"]) =>
    checks?.filter((f) => f.status === status).length ?? 0;
  return (
    <p className="flex flex-wrap gap-4 text-sm">
      {checks ? (
        <Count
          view="proofs"
          good={are("proved")}
          of={checks.length - are("skipped")}
          one="check holds"
          many="checks hold"
          skipped={are("skipped")}
          open={!are("refuted")}
        />
      ) : null}
      {tests ? (
        <Count
          view="tests"
          good={tests.filter(Boolean).length}
          of={tests.length}
          one="test passes"
          many="tests pass"
        />
      ) : null}
      <Link href="/app?view=release" className="text-link hover:underline">
        Before a release
      </Link>
    </p>
  );
}

function Count({
  view,
  good,
  of,
  one,
  many,
  skipped = 0,
  open = false,
}: {
  view: string;
  good: number;
  of: number;
  one: string;
  many: string;
  skipped?: number;
  /** Whether those that are not good are not known, rather than wrong. */
  open?: boolean;
}) {
  const status: Status = good === of ? "good" : open ? "wait" : "bad";
  return (
    <Link
      href={`/access?view=${view}`}
      className="flex items-center gap-1.5 hover:underline"
    >
      <StatusIcon status={status} />
      {good === of ? good : `${good} of ${of}`} {of === 1 ? one : many}
      {skipped ? `, ${skipped} skipped` : null}
    </Link>
  );
}
