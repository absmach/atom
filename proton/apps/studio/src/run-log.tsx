import { Button } from "@atom/ui/button";
import { cn } from "@atom/ui/cn";
import { Input } from "@atom/ui/input";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@atom/ui/select";
import { useQuery } from "@tanstack/react-query";
import { ChevronRight, Copy } from "lucide-react";
import * as React from "react";
import { copy } from "./copy";
import { ask } from "./server";

export type Level = "error" | "warn" | "info" | "debug";

/** A line of the run's log: Atom's are traced, with a time and a level; the
 * UI's server and npm say theirs as they are. */
export type Line = {
  text: string;
  level: Level;
  time: string | null;
  target: string | null;
  message: string;
};

const TRACED =
  /^(\d{4}-\d\d-\d\dT[\d:.]+Z)\s+(TRACE|DEBUG|INFO|WARN|ERROR)\s+([\w:]+):\s?(.*)$/;

export function read(text: string): Line {
  const t = TRACED.exec(text);
  if (t) {
    const level = t[2] === "TRACE" ? "debug" : (t[2].toLowerCase() as Level);
    const at = new Date(t[1]);
    const time = Number.isNaN(at.getTime())
      ? null
      : at.toLocaleTimeString([], { hour12: false });
    return { text, level, time, target: t[3], message: t[4] };
  }
  const level: Level = /\b(error|failed|panicked)\b/i.test(text)
    ? "error"
    : /\bwarn(ing)?\b/i.test(text)
      ? "warn"
      : "info";
  return { text, level, time: null, target: null, message: text };
}

const SHOWN = {
  all: "Every line",
  warn: "Warnings and errors",
  error: "Errors",
} as const;
type Shown = keyof typeof SHOWN;

/** Lines at `shown` and above, with `find` in them, case aside. */
export function only(lines: Line[], shown: Shown, find: string) {
  const want = find.trim().toLowerCase();
  return lines.filter(
    (l) =>
      (shown === "all" ||
        l.level === "error" ||
        (shown === "warn" && l.level === "warn")) &&
      (!want || l.text.toLowerCase().includes(want)),
  );
}

const TONE: Record<Level, string> = {
  error: "text-destructive",
  warn: "text-amber-600 dark:text-amber-400",
  info: "text-muted-foreground",
  debug: "text-muted-foreground/70",
};

/** The lines kept here, and the number of the first over all runs. */
export type Kept = { first: number; lines: Line[] };
type Sent = { first: number; at: number; lines: string[] };

/** What is kept once `sent` is there too. */
export function take(kept: Kept | undefined, sent: Sent): Kept {
  const fresh = sent.lines.map(read);
  const follows = kept && kept.first + kept.lines.length === sent.at;
  if (!follows) return { first: sent.at, lines: fresh };
  // Those that Studio no longer keeps go here too.
  const gone = Math.max(0, sent.first - kept.first);
  return {
    first: kept.first + gone,
    lines: [...kept.lines.slice(gone), ...fresh],
  };
}

/** The log of the run. Only new lines are asked for. */
export function useLog() {
  return useQuery({
    queryKey: ["run-log"],
    queryFn: async ({ client, queryKey, signal }) => {
      const kept = client.getQueryData<Kept>(queryKey);
      const at = kept ? kept.first + kept.lines.length : 0;
      return take(kept, await ask<Sent>(`/run/log?at=${at}`, { signal }));
    },
    // Lines never change: comparing thousands of them says nothing.
    structuralSharing: false,
  }).data;
}

/** How many lines are drawn as one, and how many of those at first: thousands
 * of lines at once would hold the page up. */
const BLOCK = 100;
const DRAWN = 10;

/** The run's log, which follows its end. */
export function Log({ kept }: { kept: Kept }) {
  const all = kept.lines;
  const [open, setOpen] = React.useState(true);
  const [shown, setShown] = React.useState<Shown>("all");
  const [find, setFind] = React.useState("");
  const [drawn, setDrawn] = React.useState(DRAWN);
  const every = shown === "all" && !find.trim();
  const seen = every ? all : only(all, shown, find);
  // Blocks begin at the same lines while the log grows and loses its first,
  // so that only the ends are drawn again.
  const from = every ? kept.first : 0;
  const blocks: [number, Line[]][] = [];
  for (let at = 0; at < seen.length; ) {
    const end = at + BLOCK - ((from + at) % BLOCK);
    blocks.push([Math.floor((from + at) / BLOCK), seen.slice(at, end)]);
    at = end;
  }
  const errors = all.filter((l) => l.level === "error").length;
  const warnings = all.filter((l) => l.level === "warn").length;
  const latest = blocks.slice(-drawn);
  const earlier =
    seen.length - latest.reduce((all, [, lines]) => all + lines.length, 0);
  const box = React.useRef<HTMLDivElement>(null);
  // How far above the end the person was when they asked for earlier lines.
  const above = React.useRef<number | null>(null);
  // New lines are followed while the end is in view, not after a scroll up.
  const atEnd = React.useRef(true);
  // biome-ignore lint/correctness/useExhaustiveDependencies: each new line
  React.useLayoutEffect(() => {
    const b = box.current;
    if (!b) return;
    if (above.current !== null) b.scrollTop = b.scrollHeight - above.current;
    else if (atEnd.current) b.scrollTop = b.scrollHeight;
    above.current = null;
  }, [kept, shown, find, open, drawn]);
  const counts = [
    `${all.length} ${all.length === 1 ? "line" : "lines"}`,
    errors ? `${errors} ${errors === 1 ? "error" : "errors"}` : null,
    warnings ? `${warnings} ${warnings === 1 ? "warning" : "warnings"}` : null,
  ].filter(Boolean);
  return (
    <section className="rounded-lg border bg-card">
      <div className="flex flex-wrap items-center gap-2 px-4 py-2">
        <button
          type="button"
          aria-expanded={open}
          className="flex grow items-center gap-1.5 text-left text-sm font-semibold"
          onClick={() => setOpen(!open)}
        >
          <ChevronRight
            className={cn("size-4 transition-transform", open && "rotate-90")}
          />
          Log
          <span
            className={cn(
              "font-normal",
              errors ? "text-destructive" : "text-muted-foreground",
            )}
          >
            {counts.join(" · ")}
          </span>
        </button>
        {open ? (
          <>
            <Input
              aria-label="Find in the log"
              placeholder="Find"
              value={find}
              onChange={(e) => setFind(e.target.value)}
              className="h-8 w-40"
            />
            <Select value={shown} onValueChange={(v) => setShown(v as Shown)}>
              <SelectTrigger
                size="sm"
                aria-label="Lines shown"
                className="w-48"
              >
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                {Object.entries(SHOWN).map(([k, label]) => (
                  <SelectItem key={k} value={k}>
                    {label}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
            <Button
              size="icon-sm"
              variant="ghost"
              aria-label="Copy the log"
              title="Copy the log"
              onClick={() =>
                copy(all.map((l) => l.text).join("\n"), "The log is copied")
              }
            >
              <Copy />
            </Button>
          </>
        ) : null}
      </div>
      {open ? (
        <div
          ref={box}
          role="log"
          aria-label="The run's log"
          onScroll={(e) => {
            const b = e.currentTarget;
            atEnd.current = b.scrollHeight - b.scrollTop - b.clientHeight < 24;
          }}
          className="h-[min(60vh,40rem)] overflow-auto border-t px-4 py-2 font-mono text-xs leading-5"
        >
          {seen.length === 0 ? (
            <p className="py-2 text-muted-foreground">
              {all.length ? "No line here is like that." : "Nothing yet."}
            </p>
          ) : (
            <>
              {earlier ? (
                <Button
                  size="sm"
                  variant="ghost"
                  className="font-sans"
                  onClick={() => {
                    const b = box.current;
                    if (b) above.current = b.scrollHeight - b.scrollTop;
                    setDrawn(drawn + DRAWN);
                  }}
                >
                  Show earlier lines · {earlier}
                </Button>
              ) : null}
              {latest.map(([n, lines]) => (
                <Block key={n} lines={lines} />
              ))}
            </>
          )}
        </div>
      ) : null}
    </section>
  );
}

/** Some lines together, drawn again only when they are others. */
const Block = React.memo(
  function Block({ lines }: { lines: Line[] }) {
    return (
      <div>
        {lines.map((l, i) => (
          // biome-ignore lint/suspicious/noArrayIndexKey: lines repeat
          <div key={i} className="flex gap-3 whitespace-pre-wrap break-all">
            {l.time ? (
              <span className="shrink-0 text-muted-foreground/70 tabular-nums">
                {l.time}
              </span>
            ) : null}
            <span className={cn("min-w-0", TONE[l.level])}>
              {l.target ? (
                <span className="text-muted-foreground/70">{l.target} </span>
              ) : null}
              <span className={l.level === "info" ? "text-foreground" : ""}>
                {l.message}
              </span>
            </span>
          </div>
        ))}
      </div>
    );
  },
  (a, b) =>
    a.lines.length === b.lines.length &&
    a.lines[0] === b.lines[0] &&
    a.lines.at(-1) === b.lines.at(-1),
);
