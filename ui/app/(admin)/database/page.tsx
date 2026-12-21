import type { Metadata } from "next";
import { Suspense } from "react";
import { DatabasePage } from "@/components/database/database-page";

export const metadata: Metadata = { title: "Database" };

export default function Page() {
  return (
    <Suspense>
      <DatabasePage />
    </Suspense>
  );
}
