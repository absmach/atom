import type { Metadata } from "next";
import { PageHeader } from "@/components/page-header";
import { PkiActionsPanel } from "@/components/pki/pki-actions-panel";

export const metadata: Metadata = { title: "PKI Actions" };

export default function PkiActionsPage() {
  return (
    <section className="grid gap-4">
      <PageHeader
        eyebrow="PKI"
        title="PKI Actions"
        description="Provision authorities, issue certificates from CSRs, revoke, and retire. Every form here fires the same GraphQL mutations the Playground exposes — the backend enforces platform vs tenant scope, so a form the caller cannot execute will surface a Forbidden error."
      />
      <PkiActionsPanel />
    </section>
  );
}
