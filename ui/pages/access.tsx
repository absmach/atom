import { AccessPage } from "@atom/access";
import { PageHeader } from "@atom/ui/page-header";
import { ConsoleDatabaseProvider } from "@/components/database/console-database";

export default function Page() {
  return (
    <div className="grid gap-6">
      <PageHeader
        title="Access"
        description="What someone may do with a record, and the rule that says so"
      />
      <ConsoleDatabaseProvider>
        <AccessPage />
      </ConsoleDatabaseProvider>
    </div>
  );
}
