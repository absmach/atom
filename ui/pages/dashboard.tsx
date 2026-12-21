import { PageHeader } from "@atom/ui/page-header";
import { DashboardOverview } from "@/components/dashboard/dashboard-overview";

export default function DashboardPage() {
  return (
    <div className="grid gap-6">
      <PageHeader
        eyebrow="Overview"
        title="Control plane overview"
        description="Operate Atom identity, tenants, credentials, audit, and operations from task-driven workflows."
      />
      <DashboardOverview />
    </div>
  );
}
