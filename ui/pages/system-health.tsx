import { PageHeader } from "@atom/ui/page-header";
import { SystemHealthPage } from "@/components/operations/system-health-page";

export default function OperationsHealthPage() {
  return (
    <section className="grid gap-4">
      <PageHeader eyebrow="Operations" title="System Health" />
      <SystemHealthPage />
    </section>
  );
}
