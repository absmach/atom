import type { ReactNode } from "react";

export function Head({
  title,
  children,
}: {
  title: string;
  children?: ReactNode;
}) {
  return (
    <header className="head">
      <h1>{title}</h1>
      {children}
    </header>
  );
}

export function Button({
  children,
  ...rest
}: {
  children: ReactNode;
  className?: string;
  onClick?: () => void;
}) {
  return (
    <button type="button" {...rest}>
      {children}
    </button>
  );
}
