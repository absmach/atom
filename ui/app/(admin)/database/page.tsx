import type { Metadata } from "next";
import { Suspense } from "react";
import { ConsoleDatabase } from "@/components/database/console-database";

export const metadata: Metadata = { title: "Database" };

export default function Page() {
  return (
    <Suspense>
      <ConsoleDatabase />
    </Suspense>
  );
}
