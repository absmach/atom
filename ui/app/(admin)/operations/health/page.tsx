import type { Metadata } from "next";
import { SystemHealthPage } from "@/components/operations/system-health-page";
import { PageHeader } from "@/components/page-header";

export const metadata: Metadata = { title: "System Health" };

export default function OperationsHealthPage() {
  return (
    <section className="grid gap-4">
      <PageHeader eyebrow="Operations" title="System Health" />
      <SystemHealthPage />
    </section>
  );
}
