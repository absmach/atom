import { PageHeader } from "@atom/ui/page-header";
import { AppDataPage } from "@/components/app-data/app-data-page";

export default function DataPage() {
  return (
    <section className="grid gap-4">
      <PageHeader
        eyebrow="Data"
        title="App data"
        description="The records of the app Atom runs, as far as you may read them. A dash is an empty value, or one you may not read."
      />
      <AppDataPage />
    </section>
  );
}
