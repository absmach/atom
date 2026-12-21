import { BrandMark } from "@atom/ui/brand";
import type { ReactNode } from "react";

/** The page around a form to sign in or sign up with. */
export function AuthCard({
  title,
  children,
}: {
  title: string;
  children: ReactNode;
}) {
  return (
    <main className="flex min-h-screen items-center justify-center wash p-4">
      <div className="w-full max-w-md rounded-xl border bg-card p-8 shadow-sm">
        <BrandMark className="mx-auto size-10" />
        <h1 className="mt-4 text-center text-xl font-semibold tracking-tight">
          {title}
        </h1>
        <div className="mt-6">{children}</div>
      </div>
    </main>
  );
}
