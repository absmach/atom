import { PageHeader } from "@atom/ui/page-header";
import { Jobs } from "@/components/operations/jobs";

export default function JobsPage() {
  return (
    <section className="grid gap-4">
      <PageHeader title="Jobs" />
      <Jobs />
    </section>
  );
}
