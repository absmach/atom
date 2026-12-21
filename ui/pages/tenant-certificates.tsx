import { useParams } from "react-router";
import { CrudWorkspace } from "@/components/crud/crud-workspace";

/** The certificates of one tenant, whichever tenant is selected. */
export default function TenantCertificatesPage() {
  return (
    <CrudWorkspace resourceKey="pki-certificates" tenantId={useParams().id} />
  );
}
