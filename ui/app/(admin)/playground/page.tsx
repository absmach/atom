import type { Metadata } from "next";
import { PageHeader } from "@/components/page-header";
import { GraphqlPlayground } from "@/components/playground/graphql-playground";

export const metadata: Metadata = { title: "Playground" };

export default function DeveloperPlaygroundPage() {
  return (
    <section className="grid gap-4">
      <PageHeader
        eyebrow="Developer"
        title="Playground"
        description="Compose, run, inspect, and reuse authenticated Atom GraphQL requests."
      />
      <GraphqlPlayground />
    </section>
  );
}
