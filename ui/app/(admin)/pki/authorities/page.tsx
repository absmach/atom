import type { Metadata } from "next";
import { CrudWorkspace } from "@/components/crud/crud-workspace";

export const metadata: Metadata = { title: "PKI Authorities" };

export default function PkiAuthoritiesPage() {
  return <CrudWorkspace resourceKey="pki-authorities" />;
}
