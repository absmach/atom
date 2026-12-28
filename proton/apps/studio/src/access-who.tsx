import { Link } from "@atom/ui/navigation";
import { Failure, type Finding, type Matrix, useRules } from "./access-rules";
import { type Status, StatusIcon } from "./status";

/** Who may do what with the app's own models, in words. */
export function Who() {
  const { data, error } = useRules<Matrix>("matrix");
  if (error) return <Failure error={error} />;
  if (!data)
    return (
      <p className="animate-wait text-sm text-muted-foreground">
        Reading the rules…
      </p>
    );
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
      </header>
      <div className="grid items-start gap-4 md:grid-cols-2">
        {data.said.map(({ model, who }) => (
          <section
            key={model}
            aria-label={model}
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
                    {may.map(({ when, actions }) => (
                      <Rule key={when} when={when} actions={actions} />
                    ))}
                  </dd>
                </div>
              ))}
            </dl>
          </section>
        ))}
      </div>
    </div>
  );
}

/** As long as a condition may be, in letters, to be read in passing. */
const SHORT = 80;

function Rule({ when, actions }: { when: string | null; actions: string[] }) {
  const may = actions.join(", ");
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
