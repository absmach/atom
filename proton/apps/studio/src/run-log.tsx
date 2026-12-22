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
import { ChevronRight, Copy } from "lucide-react";
import * as React from "react";
import { copy } from "./copy";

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

/** The run's log: open by itself while something is wrong or starting. */
export function Log({
  lines,
  open: wanted,
}: {
  lines: string[];
  open: boolean;
}) {
  const all = React.useMemo(() => lines.map(read), [lines]);
  const [open, setOpen] = React.useState(wanted);
  const [shown, setShown] = React.useState<Shown>("all");
  const [find, setFind] = React.useState("");
  // Open when it starts mattering; a person who closed it keeps it closed.
  const was = React.useRef(wanted);
  React.useEffect(() => {
    if (wanted && !was.current) setOpen(true);
    was.current = wanted;
  }, [wanted]);
  const seen = only(all, shown, find);
  const errors = all.filter((l) => l.level === "error").length;
  const warnings = all.filter((l) => l.level === "warn").length;
  const box = React.useRef<HTMLDivElement>(null);
  // New lines are followed while the end is in view, not after a scroll up.
  const atEnd = React.useRef(true);
  // biome-ignore lint/correctness/useExhaustiveDependencies: each new line
  React.useLayoutEffect(() => {
    const b = box.current;
    if (b && atEnd.current) b.scrollTop = b.scrollHeight;
  }, [seen.length, open]);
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
              onClick={() => copy(lines.join("\n"), "The log is copied")}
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
          className="max-h-96 overflow-auto border-t px-4 py-2 font-mono text-xs leading-5"
        >
          {seen.length === 0 ? (
            <p className="py-2 text-muted-foreground">
              {all.length ? "No line here is like that." : "Nothing yet."}
            </p>
          ) : (
            seen.map((l, i) => (
              // biome-ignore lint/suspicious/noArrayIndexKey: lines repeat, and only grow
              <div key={i} className="flex gap-3 whitespace-pre-wrap break-all">
                {l.time ? (
                  <span className="shrink-0 text-muted-foreground/70 tabular-nums">
                    {l.time}
                  </span>
                ) : null}
                <span className={cn("min-w-0", TONE[l.level])}>
                  {l.target ? (
                    <span className="text-muted-foreground/70">
                      {l.target}{" "}
                    </span>
                  ) : null}
                  <span className={l.level === "info" ? "text-foreground" : ""}>
                    {l.message}
                  </span>
                </span>
              </div>
            ))
          )}
        </div>
      ) : null}
    </section>
  );
}
