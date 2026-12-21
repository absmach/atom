import type { Metadata } from "next";
import { CrudWorkspace } from "@/components/crud/crud-workspace";

export const metadata: Metadata = { title: "Tenant Certificates" };

/** The certificates of one tenant, whichever tenant is selected. */
export default async function TenantCertificatesPage({
  params,
}: {
  params: Promise<{ id: string }>;
}) {
  return (
    <CrudWorkspace
      resourceKey="pki-certificates"
      tenantId={(await params).id}
    />
  );
}
