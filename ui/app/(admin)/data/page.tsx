import { Database } from "lucide-react";
import type { Metadata } from "next";
import { Suspense } from "react";
import { AppDataPage } from "@/components/app-data/app-data-page";

export const metadata: Metadata = { title: "App data" };

export default function DataPage() {
  return (
    <section className="grid gap-4">
      <div className="min-w-0">
        <div className="flex flex-wrap items-center gap-2">
          <Database className="size-5 text-primary" />
          <h1 className="text-2xl font-semibold tracking-tight">App data</h1>
        </div>
        <p className="mt-1 max-w-3xl text-sm text-muted-foreground">
          The records of the app Atom runs, as far as you may read them. A dash
          is an empty value, or one you may not read.
        </p>
      </div>
      <Suspense>
        <AppDataPage />
      </Suspense>
    </section>
  );
}
