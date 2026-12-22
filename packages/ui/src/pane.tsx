"use client";

import * as React from "react";
import { cn } from "./cn";

/** How someone left a pane. */
export type PaneView = { width?: number };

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

/** A pane beside the rest of a page, as wide as it was last dragged. */
export function Pane({
  name,
  label,
  side,
  width: first,
  least,
  most = Number.POSITIVE_INFINITY,
  className,
  children,
}: {
  /** What it is kept under. */
  name: string;
  label: string;
  side: "left" | "right";
  width: number;
  least: number;
  most?: number;
  className?: string;
  children: React.ReactNode;
}) {
  const keeper = React.useContext(PaneKeeperContext);
  const pane = React.useRef<HTMLElement>(null);
  const [view, setView] = React.useState(() => keeper.load(name));
  const width = view.width ?? first;
  const left = side === "left";

  function resize(to: number) {
    const room = Math.min(most, Math.max(least, innerWidth - REST));
    const next = {
      ...view,
      width: Math.round(Math.min(Math.max(to, least), room)),
    };
    setView(next);
    keeper.keep(name, next);
  }
  return (
    <aside
      ref={pane}
      aria-label={label}
      // The window may have become smaller since the width was kept.
      style={{ width: `min(${width}px, max(${least}px, 100vw - ${REST}px))` }}
      className={cn(
        "relative flex min-w-0 shrink-0 flex-col bg-card",
        left ? "border-r" : "border-l",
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
        {children}
      </div>
    </aside>
  );
}
