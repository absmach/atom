import { PageHeader } from "@atom/ui/page-header";
import type { Metadata } from "next";
import { AuditLogPage } from "@/components/audit/audit-log-page";

export const metadata: Metadata = { title: "Audit Logs" };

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
