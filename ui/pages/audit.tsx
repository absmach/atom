import { PageHeader } from "@atom/ui/page-header";
import { AuditLogPage } from "@/components/audit/audit-log-page";

export default function AuditPage() {
  return (
    <section className="grid gap-4">
      <PageHeader
        eyebrow="Identity & access"
        title="Audit Logs"
        description="Immutable record of identity and authorization activity across the platform."
      />
      <AuditLogPage />
    </section>
  );
}
