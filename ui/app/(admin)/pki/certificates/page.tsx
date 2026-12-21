import type { Metadata } from "next";
import { CrudWorkspace } from "@/components/crud/crud-workspace";

export const metadata: Metadata = { title: "PKI Certificates" };

export default function PkiCertificatesPage() {
  return <CrudWorkspace resourceKey="pki-certificates" />;
}
