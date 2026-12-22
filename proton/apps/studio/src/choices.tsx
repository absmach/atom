import { cn } from "@atom/ui/cn";
import { Input } from "@atom/ui/input";
import { Check, LoaderCircle } from "lucide-react";
import * as React from "react";

/** Where someone is in a few steps, from 1. */
export function Steps({ steps, at }: { steps: string[]; at: number }) {
  return (
    <ol className="flex items-center gap-2 text-sm">
      {steps.map((s, i) => (
        <li
          key={s}
          aria-current={i + 1 === at ? "step" : undefined}
          className={cn(
            "flex items-center gap-2 text-muted-foreground",
            i + 1 === at && "font-medium text-foreground",
          )}
        >
          {i > 0 ? <span className="h-px w-6 bg-border" /> : null}
          <span
            className={cn(
              "grid size-5 place-items-center rounded-full border text-xs",
              i + 1 === at && "border-link bg-link text-white",
              i + 1 < at && "border-link text-link",
            )}
          >
            {i + 1 < at ? <Check className="size-3" /> : i + 1}
          </span>
          {s}
        </li>
      ))}
    </ol>
  );
}

/** Answers to pick from, several or none, and room for one's own. */
export function Choice({
  title,
  options,
  hints,
  picked,
  said,
  onChange,
}: {
  title: string;
  options: string[];
  hints?: string[];
  picked: string[];
  /** In their own words, where there is room for them. */
  said?: string;
  onChange: (change: { picked?: string[]; said?: string }) => void;
}) {
  return (
    <fieldset className="grid gap-2">
      <legend className="mb-2 font-medium">{title}</legend>
      <div className="flex flex-wrap gap-2">
        {options.map((o, i) => {
          const on = picked.includes(o);
          return (
            <button
              key={o}
              type="button"
              aria-pressed={on}
              title={hints?.[i]}
              className={cn(
                "flex items-center gap-1.5 rounded-full border bg-card px-3 py-1.5 text-sm hover:border-link",
                on && "border-link bg-tint text-link",
              )}
              onClick={() =>
                onChange({
                  picked: on ? picked.filter((p) => p !== o) : [...picked, o],
                })
              }
            >
              {on ? <Check className="size-3.5" /> : null}
              {o}
            </button>
          );
        })}
      </div>
      {said === undefined ? null : (
        <Input
          aria-label={`${title} In your own words`}
          placeholder="Something else…"
          className="max-w-md bg-card"
          value={said}
          onChange={(e) => onChange({ said: e.target.value })}
        />
      )}
    </fieldset>
  );
}

/** An agent is thinking; for how long already, once it takes a while. */
export function Waiting({ title, says }: { title: string; says: string }) {
  const [seconds, setSeconds] = React.useState(0);
  React.useEffect(() => {
    const every = setInterval(() => setSeconds((s) => s + 1), 1000);
    return () => clearInterval(every);
  }, []);
  return (
    <output className="grid gap-2 rounded-xl border bg-card p-6">
      <p className="flex items-center gap-2 font-medium">
        <LoaderCircle className="size-4 animate-spin text-link" />
        {title}…
        {seconds > 4 ? (
          <span className="text-sm font-normal text-muted-foreground tabular-nums">
            {seconds} s
          </span>
        ) : null}
      </p>
      <p className="text-sm text-muted-foreground">{says}</p>
    </output>
  );
}
