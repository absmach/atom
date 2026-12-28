import { PageHeader } from "@atom/ui/page-header";
import * as React from "react";
import { AppDataPage } from "@/components/app-data/app-data-page";
import { useCaller } from "@/components/app-shell/console";

export default function DataPage() {
  const { session, name, kind } = useCaller();
  const caller = React.useMemo(
    () => ({ id: session.entityId, name, kind }),
    [session.entityId, name, kind],
  );
  return (
    <section className="grid gap-4">
      <PageHeader
        title="Data"
        description="Your app's records, as far as you may read them. A dash is empty, or not yours to read."
      />
      <AppDataPage caller={caller} />
    </section>
  );
}
