import type { Metadata } from "next";
import { CrudWorkspace } from "@/components/crud/crud-workspace";

export const metadata: Metadata = { title: "Entities" };

export default function EntitiesPage() {
  return <CrudWorkspace resourceKey="entities" />;
}
