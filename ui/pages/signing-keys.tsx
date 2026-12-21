import { PageHeader } from "@atom/ui/page-header";
import { SigningKeysPage } from "@/components/operations/signing-keys-page";

export default function OperationsSigningKeysPage() {
  return (
    <section className="grid gap-4">
      <PageHeader eyebrow="Operations" title="Signing Keys" />
      <SigningKeysPage />
    </section>
  );
}
