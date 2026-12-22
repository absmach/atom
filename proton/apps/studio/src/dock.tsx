import * as React from "react";

/** A pane at the right, as wide as it was last dragged. */
export function Dock({
  name,
  label,
  width: first,
  children,
}: {
  /** What its width is kept under. */
  name: string;
  label: string;
  width: number;
  children: React.ReactNode;
}) {
  const kept = `proton-${name}-width`;
  const pane = React.useRef<HTMLElement>(null);
  const [width, setWidth] = React.useState(
    () => Number(localStorage.getItem(kept)) || first,
  );
  const fits = (w: number) =>
    Math.round(Math.min(Math.max(w, 320), Math.max(320, innerWidth - 480)));
  function resize(to: number) {
    setWidth(fits(to));
    localStorage.setItem(kept, String(fits(to)));
  }
  return (
    <aside
      ref={pane}
      aria-label={label}
      // The window may have become smaller since the width was kept.
      style={{ width: `min(${width}px, max(320px, 100vw - 480px))` }}
      className="relative flex min-w-0 shrink-0 flex-col border-l bg-card"
    >
      {/* biome-ignore lint/a11y/useSemanticElements: a rule cannot be dragged */}
      <div
        role="separator"
        aria-orientation="vertical"
        aria-label={`Width of ${label}`}
        aria-valuenow={width}
        tabIndex={0}
        className="absolute inset-y-0 -left-1 z-10 w-2 cursor-col-resize hover:bg-link/20 focus-visible:bg-link/30 focus-visible:outline-none"
        onPointerDown={(e) => e.currentTarget.setPointerCapture(e.pointerId)}
        onPointerMove={(e) => {
          if (e.currentTarget.hasPointerCapture(e.pointerId))
            resize(
              (pane.current?.getBoundingClientRect().right ?? 0) - e.clientX,
            );
        }}
        onKeyDown={(e) => {
          if (e.key === "ArrowLeft") resize(width + 20);
          if (e.key === "ArrowRight") resize(width - 20);
        }}
      />
      <div className="flex min-h-0 min-w-0 grow flex-col overflow-hidden">
        {children}
      </div>
    </aside>
  );
}
