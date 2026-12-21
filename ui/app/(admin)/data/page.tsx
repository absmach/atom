import type { Metadata } from "next";
import { Suspense } from "react";
import { AppDataPage } from "@/components/app-data/app-data-page";
import { PageHeader } from "@/components/page-header";

export const metadata: Metadata = { title: "App data" };

export default function DataPage() {
  return (
    <section className="grid gap-4">
      <PageHeader
        eyebrow="Data"
        title="App data"
        description="The records of the app Atom runs, as far as you may read them. A dash is an empty value, or one you may not read."
      />
      <Suspense>
        <AppDataPage />
      </Suspense>
    </section>
  );
}
