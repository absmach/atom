"use client";

import { ArrowLeftRight, PanelLeftClose, PanelRightClose } from "lucide-react";
import * as React from "react";
import { Button } from "./button";
import { cn } from "./cn";

/** How someone left a pane, or another part of a page that opens. */
export type PaneView = { width?: number; side?: Side; open?: boolean };

type Side = "left" | "right";

/** Where panes are kept as they were left. */
export type PaneKeeper = {
  load: (name: string) => PaneView;
  keep: (name: string, view: PaneView) => void;
};

/** With the browser, for a page that is always at the same address. */
const BROWSER: PaneKeeper = {
  load(name) {
    try {
      return JSON.parse(localStorage.getItem(`atom-pane-${name}`) ?? "{}");
    } catch {
      return {};
    }
  },
  keep(name, view) {
    localStorage.setItem(`atom-pane-${name}`, JSON.stringify(view));
  },
};

export const PaneKeeperContext = React.createContext(BROWSER);

/** What the rest of the window keeps, however wide a pane is dragged. */
const REST = 480;
const STEP = 20;

const Placed = React.createContext<{
  label: string;
  side: Side;
  move: (to: Side) => void;
  hide?: () => void;
} | null>(null);

/** For the corner of the pane it is in: puts it at the other side of what is
 * beside it, and hides it where the page can show it again. */
export function PaneButtons({ className }: { className?: string }) {
  const pane = React.useContext(Placed);
  if (!pane) return null;
  const to = pane.side === "left" ? "right" : "left";
  return (
    <div className={cn("flex shrink-0 items-center", className)}>
      <Button
        size="icon-sm"
        variant="ghost"
        className="text-muted-foreground"
        aria-label={`Move to the ${to}`}
        title={`Move to the ${to}`}
        onClick={() => pane.move(to)}
      >
        <ArrowLeftRight />
      </Button>
      {pane.hide ? (
        <Button
          size="icon-sm"
          variant="ghost"
          aria-label={`Hide ${pane.label}`}
          title={`Hide ${pane.label}`}
          onClick={pane.hide}
        >
          {pane.side === "left" ? <PanelLeftClose /> : <PanelRightClose />}
        </Button>
      ) : null}
    </div>
  );
}

/** A pane beside the rest of a page, as wide as it was last dragged. */
export function Pane({
  name,
  label,
  side: starts,
  width: first,
  least,
  most = Number.POSITIVE_INFINITY,
  onHide,
  className,
  children,
}: {
  /** What it is kept under. */
  name: string;
  label: string;
  /** Where it is until it is moved. */
  side: Side;
  width: number;
  least: number;
  most?: number;
  /** Hides it, where the page has a way to show it again. */
  onHide?: () => void;
  className?: string;
  children: React.ReactNode;
}) {
  const keeper = React.useContext(PaneKeeperContext);
  const pane = React.useRef<HTMLElement>(null);
  const [view, setView] = React.useState(() => keeper.load(name));
  const width = view.width ?? first;
  const side = view.side ?? starts;
  const left = side === "left";

  function change(to: PaneView) {
    const next = { ...view, ...to };
    setView(next);
    keeper.keep(name, next);
  }
  function resize(to: number) {
    const room = Math.min(most, Math.max(least, innerWidth - REST));
    change({ width: Math.round(Math.min(Math.max(to, least), room)) });
  }
  return (
    <aside
      ref={pane}
      aria-label={label}
      // The window may have become smaller since the width was kept.
      style={{ width: `min(${width}px, max(${least}px, 100vw - ${REST}px))` }}
      className={cn(
        "relative flex min-w-0 shrink-0 flex-col bg-card",
        // By order alone: what is in it, such as a terminal, stays as it is.
        left ? "-order-1 border-r" : "order-1 border-l",
        className,
      )}
    >
      {/* biome-ignore lint/a11y/useSemanticElements: a rule cannot be dragged */}
      <div
        role="separator"
        aria-orientation="vertical"
        aria-label={`Width of ${label}`}
        aria-valuenow={width}
        tabIndex={0}
        className={cn(
          "absolute inset-y-0 z-10 w-2 cursor-col-resize touch-none hover:bg-link/20 focus-visible:bg-link/30 focus-visible:outline-none",
          // Beside a scroll bar of the pane, not over it.
          left ? "-right-1.5" : "-left-1.5",
        )}
        onPointerDown={(e) => e.currentTarget.setPointerCapture(e.pointerId)}
        onPointerMove={(e) => {
          if (!e.currentTarget.hasPointerCapture(e.pointerId)) return;
          const at = pane.current?.getBoundingClientRect();
          if (at) resize(left ? e.clientX - at.left : at.right - e.clientX);
        }}
        onKeyDown={(e) => {
          if (e.key === "ArrowLeft") resize(width + (left ? -STEP : STEP));
          if (e.key === "ArrowRight") resize(width + (left ? STEP : -STEP));
        }}
      />
      <div className="flex min-h-0 min-w-0 grow flex-col overflow-hidden">
        <Placed
          value={{
            label,
            side,
            move: (to) => change({ side: to }),
            hide: onHide,
          }}
        >
          {children}
        </Placed>
      </div>
    </aside>
  );
}
