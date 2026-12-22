import { cn } from "@atom/ui/cn";
import * as React from "react";
import "./fonts/fonts.css";
import WORDS from "./fonts/words.json";
import type { Settings } from "./ui";

/** What the sketches are drawn in: the palette that was picked, or Studio's
 * own colors until one is. */
export const inks = (s: Settings) =>
  ({
    "--paper": s.background || "var(--muted)",
    "--ink": s.text || "var(--foreground)",
    "--lead": s.color || "var(--link)",
    "--also": s.accent || "var(--link)",
  }) as React.CSSProperties;

const LINE = "rounded-full bg-(--ink)/20";
const BLOCK = "rounded bg-(--ink)/10";
const LEAD = "bg-(--lead)";

/** `n` of the same. */
const times = (n: number, of: (i: number) => React.ReactNode) =>
  Array.from({ length: n }, (_, i) => (
    // biome-ignore lint/suspicious/noArrayIndexKey: they never change
    <React.Fragment key={i}>{of(i)}</React.Fragment>
  ));

function Paper({
  className,
  children,
}: {
  className?: string;
  children: React.ReactNode;
}) {
  return (
    <span
      aria-hidden
      className={cn(
        "flex h-24 gap-1.5 overflow-hidden rounded-md bg-(--paper) p-2 ring-1 ring-foreground/10 [&_span]:block",
        className,
      )}
    >
      {children}
    </span>
  );
}

const LAYOUTS: Record<string, React.ReactNode> = {
  Sidebar: (
    <Paper>
      <span className={cn(BLOCK, "w-1/4 space-y-1 p-1.5")}>
        <span className={cn(LEAD, "h-1.5 rounded-full")} />
        {times(3, () => (
          <span className={cn(LINE, "h-1.5")} />
        ))}
      </span>
      <span className="flex! flex-1 flex-col gap-1.5">
        <span className={cn(BLOCK, "h-3")} />
        <span className="grid! flex-1 grid-cols-3 gap-1.5">
          {times(3, () => (
            <span className={BLOCK} />
          ))}
        </span>
      </span>
    </Paper>
  ),
  "Top navigation": (
    <Paper className="flex-col">
      <span className={cn(BLOCK, "flex! h-4 items-center gap-1.5 px-1.5")}>
        <span className={cn(LEAD, "size-2 rounded-full")} />
        {times(3, () => (
          <span className={cn(LINE, "h-1.5 w-6")} />
        ))}
      </span>
      <span className="grid! flex-1 grid-cols-2 gap-1.5">
        {times(4, () => (
          <span className={BLOCK} />
        ))}
      </span>
    </Paper>
  ),
  Dashboard: (
    <Paper className="flex-col">
      <span className="grid! h-5 grid-cols-4 gap-1.5">
        {times(4, () => (
          <span className={cn(BLOCK, "space-y-0.5 p-1")}>
            <span className={cn(LINE, "h-1 w-1/2")} />
            <span className={cn(LINE, "h-1.5 w-3/4")} />
          </span>
        ))}
      </span>
      <span className="flex! flex-1 gap-1.5">
        <span className={cn(BLOCK, "flex! flex-1 items-end gap-1 p-1.5")}>
          {[40, 65, 50, 85, 70, 95].map((height) => (
            <span
              key={height}
              className={cn(LEAD, "flex-1 rounded-sm")}
              style={{ height: `${height}%` }}
            />
          ))}
        </span>
        <span className={cn(BLOCK, "w-1/3 space-y-1 p-1.5")}>
          {times(4, () => (
            <span className={cn(LINE, "h-1.5")} />
          ))}
        </span>
      </span>
    </Paper>
  ),
  "List and detail": (
    <Paper>
      <span className={cn(BLOCK, "w-2/5 space-y-1 p-1.5")}>
        {times(4, (i) => (
          <span
            className={cn("h-3 rounded", i === 1 ? LEAD : "bg-(--ink)/15")}
          />
        ))}
      </span>
      <span className={cn(BLOCK, "flex! flex-1 flex-col gap-1.5 p-1.5")}>
        <span className={cn(LINE, "h-2 w-1/2")} />
        <span className={cn(BLOCK, "flex-1")} />
      </span>
    </Paper>
  ),
  Cards: (
    <Paper className="flex-col">
      <span className="flex! h-3 items-center gap-1.5">
        <span className={cn(BLOCK, "h-3 flex-1")} />
        <span className={cn(LEAD, "h-2 w-5 rounded-full")} />
        <span className={cn(LINE, "h-2 w-5")} />
      </span>
      <span className="grid! flex-1 grid-cols-4 gap-1.5">
        {times(8, () => (
          <span className={cn(BLOCK, "flex! flex-col overflow-hidden")}>
            <span className="flex-1 bg-(--ink)/15" />
            <span className="h-1.5" />
          </span>
        ))}
      </span>
    </Paper>
  ),
  Board: (
    <Paper className="grid grid-cols-3">
      {times(3, (column) => (
        <span className={cn(BLOCK, "space-y-1 p-1")}>
          <span className={cn(LINE, "h-1 w-1/2")} />
          {times(3 - column, (i) => (
            <span
              className={cn(
                "h-3.5 rounded",
                column === 1 && i === 0 ? LEAD : "bg-(--ink)/15",
              )}
            />
          ))}
        </span>
      ))}
    </Paper>
  ),
  Calendar: (
    <Paper>
      <span className={cn(BLOCK, "grid! flex-1 grid-cols-7 gap-0.5 p-1")}>
        {times(28, (day) => (
          <span
            className={cn("rounded-sm", day === 16 ? LEAD : "bg-(--ink)/15")}
          />
        ))}
      </span>
      <span className={cn(BLOCK, "w-1/4 space-y-1 p-1")}>
        <span className={cn(LINE, "h-1 w-2/3")} />
        {times(3, () => (
          <span className="h-3 rounded bg-(--ink)/15" />
        ))}
      </span>
    </Paper>
  ),
  Inbox: (
    <Paper>
      <span className="w-1/6 space-y-1 pt-0.5">
        {times(4, () => (
          <span className={cn(LINE, "h-1")} />
        ))}
      </span>
      <span className={cn(BLOCK, "w-1/3 space-y-1 p-1")}>
        {times(4, (i) => (
          <span
            className={cn("h-3 rounded", i === 0 ? LEAD : "bg-(--ink)/15")}
          />
        ))}
      </span>
      <span className={cn(BLOCK, "flex! flex-1 flex-col gap-1 p-1")}>
        <span className="h-2.5 w-3/4 rounded bg-(--ink)/15" />
        <span className="ml-auto h-2.5 w-2/3 rounded bg-(--ink)/25" />
        <span className={cn(LINE, "mt-auto h-2.5")} />
      </span>
    </Paper>
  ),
  Feed: (
    <Paper className="justify-center">
      <span className="flex! w-1/2 flex-col gap-1.5">
        <span className={cn(BLOCK, "flex! h-4 items-center justify-end px-1")}>
          <span className={cn(LEAD, "h-2 w-4 rounded-full")} />
        </span>
        {times(2, () => (
          <span className={cn(BLOCK, "flex! flex-1 gap-1 p-1")}>
            <span className="size-2 shrink-0 rounded-full bg-(--ink)/25" />
            <span className="flex-1 space-y-0.5">
              <span className={cn(LINE, "h-1 w-1/2")} />
              <span className={cn(LINE, "h-1")} />
            </span>
          </span>
        ))}
      </span>
    </Paper>
  ),
};

/** The same page, a title, a button and a list, in each feel. */
const FEELS: Record<string, React.ReactNode> = {
  Calm: (
    <Paper className="flex-col gap-2.5 px-6 py-3">
      <span className="flex! items-center justify-between">
        <span className="h-2 w-1/3 rounded-full bg-(--ink)/45" />
        <span className={cn(LEAD, "h-2.5 w-7 rounded")} />
      </span>
      {times(2, () => (
        <span className="space-y-1.5 border-b border-(--ink)/10 pb-2">
          <span className={cn(LINE, "h-1.5 w-2/5")} />
          <span className={cn(LINE, "h-1 w-3/5 opacity-60")} />
        </span>
      ))}
    </Paper>
  ),
  Compact: (
    <Paper className="flex-col gap-1 p-1.5">
      <span className="flex! items-center gap-1">
        <span className="h-1.5 w-1/4 rounded-sm bg-(--ink)/45" />
        <span className="ml-auto h-2 w-4 rounded-sm bg-(--ink)/15" />
        <span className="h-2 w-4 rounded-sm bg-(--ink)/15" />
        <span className={cn(LEAD, "h-2 w-5 rounded-sm")} />
      </span>
      <span className="flex-1 divide-y divide-(--ink)/15 rounded-sm border border-(--ink)/20">
        {times(8, (row) => (
          <span
            className={cn(
              "grid! h-[12.5%] grid-cols-[2fr_1fr_1fr_1fr] items-center gap-1 px-1",
              row === 0 && "bg-(--ink)/15",
            )}
          >
            {times(4, (i) => (
              <span
                className={cn(
                  "h-0.75 rounded-sm bg-(--ink)/30",
                  i === 3 && row % 3 === 1 && "bg-(--also)",
                )}
              />
            ))}
          </span>
        ))}
      </span>
    </Paper>
  ),
  Friendly: (
    <Paper className="items-center gap-3 px-3">
      <span className="grid! size-17 shrink-0 place-items-center rounded-2xl bg-(--also)/30">
        <span className="size-7 rounded-full bg-(--also)" />
      </span>
      <span className="flex-1 space-y-2">
        <span className="h-3 w-4/5 rounded-full bg-(--ink)/45" />
        <span className={cn(LINE, "h-2")} />
        <span className={cn(LEAD, "h-5 w-3/4 rounded-full")} />
      </span>
    </Paper>
  ),
};

const DEVICES: Record<string, React.ReactNode> = {
  desktop: (
    <Paper className="items-center justify-center">
      <span className="h-18 w-32 rounded border-2 border-(--ink)/30 p-1">
        <span className="flex! h-full gap-1">
          <span className={cn(BLOCK, "w-1/4")} />
          <span className="grid! flex-1 grid-cols-3 gap-1">
            {times(6, (i) => (
              <span className={i === 0 ? cn(LEAD, "rounded") : BLOCK} />
            ))}
          </span>
        </span>
      </span>
    </Paper>
  ),
  phone: (
    <Paper className="items-center justify-center">
      <span className="flex! h-20 w-11 flex-col gap-1 rounded-lg border-2 border-(--ink)/30 p-1">
        <span className={cn(LEAD, "h-3 rounded")} />
        {times(3, () => (
          <span className={cn(BLOCK, "h-2.5")} />
        ))}
        <span className="mt-auto flex! justify-around">
          {times(3, () => (
            <span className="size-1.5 rounded-full bg-(--ink)/35" />
          ))}
        </span>
      </span>
    </Paper>
  ),
};

export const sketch = {
  layout: (of: string) => LAYOUTS[of],
  feel: (of: string) => FEELS[of],
  device: (of: string) => DEVICES[of],
  /** A heading and a line, each in its own font. */
  type: (font: { heading: string; body: string; stack: string } | undefined) =>
    font ? (
      <Paper className="flex-col justify-center gap-1 whitespace-nowrap px-3 text-(--ink)">
        <span
          className="text-xl leading-tight"
          style={{ fontFamily: `"heading ${font.heading}", ${font.stack}` }}
        >
          {WORDS.heading}
        </span>
        <span
          className="text-xs opacity-80"
          style={{ fontFamily: `"body ${font.body}", sans-serif` }}
        >
          {WORDS.body}
        </span>
      </Paper>
    ) : null,
};
