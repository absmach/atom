import { Button } from "@atom/ui/button";
import { Eye } from "lucide-react";
import * as React from "react";
import { toast } from "sonner";
import { stopViewing } from "@/lib/auth/session";

const stop = () =>
  stopViewing().catch((caught) =>
    toast.error(caught instanceof Error ? caught.message : "Still viewing"),
  );

/** In place of the console, once the time of a viewing is over. */
export function ViewingEnded() {
  return (
    <main className="mx-auto grid w-full max-w-lg justify-items-center gap-4 p-8 text-center">
      <h1 className="font-semibold text-lg">The viewing has ended</h1>
      <p className="text-muted-foreground text-sm">
        First close the pages of the app that you opened while viewing. They
        still show what the user saw, and what they do next may be done as you.
      </p>
      <Button onClick={stop}>Go on as yourself</Button>
    </main>
  );
}

/** Says that all of the console is read as someone else, and ends it. */
export function ViewingBar({
  name,
  until,
}: {
  name: string;
  until: string | null;
}) {
  const end = until ? Date.parse(until) : Number.NaN;
  const [now, setNow] = React.useState(Date.now);
  React.useEffect(() => {
    const timer = setInterval(() => {
      setNow(Date.now());
      if (Date.now() >= end) window.location.reload();
    }, 5000);
    return () => clearInterval(timer);
  }, [end]);
  const minutes = Math.max(1, Math.ceil((end - now) / 60_000));

  return (
    <section
      aria-label="Viewing"
      className="sticky top-0 z-20 flex animate-arrive items-center gap-2 border-b bg-tint px-3 py-1.5 text-sm text-link lg:px-5"
    >
      <Eye aria-hidden="true" className="size-4 shrink-0" />
      <span className="min-w-0 grow truncate">
        Viewing as <strong className="font-semibold">{name}</strong>, read only
        {Number.isNaN(end) ? "" : ` · ${minutes} min left`}
      </span>
      <Button size="sm" variant="outline" onClick={stop}>
        Stop
      </Button>
    </section>
  );
}
