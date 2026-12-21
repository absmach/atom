import type * as React from "react";

/** The top of a page: where it belongs, what it is, and what to do on it. */
export function PageHeader({
  eyebrow,
  title,
  description,
  actions,
  children,
}: {
  eyebrow?: string;
  title: string;
  description?: React.ReactNode;
  actions?: React.ReactNode;
  /** Beside the title: the state of what the page is about. */
  children?: React.ReactNode;
}) {
  return (
    <header className="flex flex-wrap items-start justify-between gap-4">
      <div className="min-w-0">
        {eyebrow ? (
          <p className="mb-1.5 text-[0.7rem] font-semibold tracking-widest text-muted-foreground uppercase">
            {eyebrow}
          </p>
        ) : null}
        <div className="flex flex-wrap items-center gap-2">
          <h1 className="min-w-0 text-[1.75rem] leading-9 font-semibold tracking-tight break-words">
            {title}
          </h1>
          {children}
        </div>
        {description ? (
          <div className="mt-1 max-w-3xl text-[0.95rem] text-muted-foreground">
            {description}
          </div>
        ) : null}
      </div>
      {actions ? (
        <div className="flex flex-wrap items-center gap-2">{actions}</div>
      ) : null}
    </header>
  );
}
