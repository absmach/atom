import type { Metadata } from "next";
import { CrudWorkspace } from "@/components/crud/crud-workspace";

export const metadata: Metadata = { title: "Tenants" };

export default function TenantsPage() {
  return <CrudWorkspace resourceKey="tenants" />;
}
