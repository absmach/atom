import { Button } from "@atom/ui/button";
import { useQuery } from "@tanstack/react-query";
import { Check } from "lucide-react";
import { Failure, type Finding, WithExample } from "./access-rules";
import { AskAgent } from "./ask-agent";
import { BeforeRelease } from "./release";
import { ask } from "./server";
import { StatusIcon } from "./status";
import { useWork } from "./work";

type Held = { text: string; finding?: Finding };
type Review = {
  /** An agent is at work: what it changes is compared once it is done. */
  working: boolean;
  /** None before anyone accepted anything. */
  review: { id: string; since: number | null; held: Held[] } | null;
};

/** What changed: since a person last agreed to it here, and since a release. */
export function Changes() {
  return (
    <div className="grid gap-8">
      <Accepted />
      <BeforeRelease />
    </div>
  );
}

/** What is wider in who may do what than a person last agreed to, whoever
 * changed it. */
function Accepted() {
  const { data, error } = useQuery({
    queryKey: ["review"],
    queryFn: ({ signal }) => ask<Review>("/review", { signal }),
    retry: false,
  });
  const accept = useWork(
    (id: string) => ask("/review/accept", { body: { id } }),
    () => "Accepted",
  );
  if (error) return <Failure error={error} />;
  if (!data)
    return (
      <p className="animate-pulse text-sm text-muted-foreground">
        Comparing the rules…
      </p>
    );
  const { working, review } = data;
  if (working || !review)
    return (
      <p className="text-sm text-muted-foreground">
        {working
          ? "An agent is at work. What it changes is compared once it is done."
          : "Nothing to compare with yet. The app is compared with itself as it is once its rules compile."}
      </p>
    );
  const { id, since, held } = review;
  const then = since ? new Date(since * 1000).toLocaleString() : "before";
  if (!held.length)
    return (
      <p className="flex items-center gap-2 text-sm">
        <StatusIcon status="good" />
        Nobody may do more than you accepted ({then}).
      </p>
    );
  return (
    <section className="grid gap-3">
      <div className="flex flex-wrap items-center gap-2">
        <div className="min-w-0 grow">
          <h2 className="font-semibold">For you to accept</h2>
          <p className="text-sm text-muted-foreground">
            What is wider, or checked less, than what you accepted ({then}).
          </p>
        </div>
        <AskAgent task={{ task: "put_back" }}>
          Have the agent put it back
        </AskAgent>
        <Button
          size="sm"
          disabled={accept.isPending}
          onClick={() => accept.mutate(id)}
        >
          <Check /> {held.length > 1 ? `Accept all ${held.length}` : "Accept"}
        </Button>
      </div>
      <ul className="grid gap-2">
        {held.map((h) => (
          <li key={h.text} className="rounded-lg border bg-card">
            <HeldRow held={h} />
          </li>
        ))}
      </ul>
    </section>
  );
}

function HeldRow({ held }: { held: Held }) {
  const about = (
    <span className="flex min-w-0 grow items-start gap-2 text-sm">
      <StatusIcon status="wait" className="mt-0.5" />
      {held.text.charAt(0).toUpperCase() + held.text.slice(1)}
    </span>
  );
  const example = held.finding?.counterexample;
  return example ? (
    <WithExample about={about} example={example} />
  ) : (
    <div className="px-4 py-2.5">{about}</div>
  );
}
