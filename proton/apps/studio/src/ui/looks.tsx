import { Button } from "@atom/ui/button";
import { cn } from "@atom/ui/cn";
import { CircleCheck } from "lucide-react";
import * as React from "react";
import type { Palette } from "./ui";

/** The first few, and the rest when asked for. */
function useFew<T>(all: T[], few: number, chosen: (of: T) => boolean) {
  const [more, setMore] = React.useState(false);
  // One chosen among the rest is not hidden.
  const shown = more ? all : all.filter((a, i) => i < few || chosen(a));
  return {
    shown,
    more:
      shown.length < all.length ? (
        <Button
          type="button"
          size="sm"
          variant="ghost"
          onClick={() => setMore(true)}
        >
          {all.length - shown.length} more
        </Button>
      ) : null,
  };
}

const CARD =
  "rounded-lg border bg-card text-left text-sm hover:border-foreground/30 aria-pressed:border-link aria-pressed:ring-1 aria-pressed:ring-link";

/** Palettes as a small page in each: those made for this app come first. */
export function Palettes({
  own,
  all,
  color,
  background,
  onPick,
}: {
  own: Palette[];
  all: Palette[];
  color: string;
  background: string;
  onPick: (p: Palette | null) => void;
}) {
  const is = ({ colors: c }: Palette) =>
    c.primary === color && c.background === background;
  const { shown, more } = useFew(all, Math.max(3, 9 - own.length), is);
  return (
    <div className="@container grid justify-items-start gap-2">
      <div className="grid w-full grid-cols-2 gap-2 @md:grid-cols-3">
        {[...own, ...shown].map((p, i) => {
          const on = is(p);
          const { primary, accent, background, text } = p.colors;
          return (
            <button
              key={`${i} ${p.label}`}
              type="button"
              aria-pressed={on}
              className={cn(CARD, "overflow-hidden")}
              onClick={() => onPick(on ? null : p)}
            >
              <span
                aria-hidden
                className="grid gap-1.5 p-3"
                style={{ background, color: text }}
              >
                <span className="text-sm font-semibold">Aa</span>
                <span className="flex items-center gap-1.5">
                  <span
                    className="h-4 w-12 rounded"
                    style={{ background: primary }}
                  />
                  <span
                    className="size-4 rounded-full"
                    style={{ background: accent }}
                  />
                </span>
              </span>
              <span className="block border-t px-3 py-1.5">
                {p.label}
                {i < own.length ? (
                  <span className="text-muted-foreground"> · for this app</span>
                ) : null}
              </span>
            </button>
          );
        })}
      </div>
      {more}
    </div>
  );
}

/** Choices with a line about each, and a picture. */
export function Cards({
  label,
  of,
  few = of.length,
  value,
  picture,
  onPick,
}: {
  label: string;
  of: [string, string][];
  few?: number;
  value: string;
  /** Each drawn, where it can be. */
  picture?: (of: string) => React.ReactNode;
  onPick: (value: string) => void;
}) {
  const { shown, more } = useFew(of, few, ([v]) => v === value);
  return (
    <fieldset aria-label={label} className="grid justify-items-start gap-2">
      <div className="grid w-full gap-2 sm:grid-cols-3">
        {shown.map(([v, about]) => (
          <button
            key={v}
            type="button"
            aria-pressed={v === value}
            className={cn(
              CARD,
              "grid content-start gap-0.5",
              picture ? "p-2" : "p-3",
            )}
            onClick={() => onPick(v === value ? "" : v)}
          >
            {picture?.(v)}
            <span
              className={cn(
                "flex items-center justify-between font-medium",
                picture && "mt-1.5 px-1",
              )}
            >
              <span className="first-letter:uppercase">{v}</span>
              {v === value ? (
                <CircleCheck aria-hidden className="size-4 text-link" />
              ) : null}
            </span>
            <span
              className={cn(
                "text-muted-foreground",
                picture && "px-1 pb-1 text-xs",
              )}
            >
              {about}
            </span>
          </button>
        ))}
      </div>
      {more}
    </fieldset>
  );
}
