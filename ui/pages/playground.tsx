import { PageHeader } from "@atom/ui/page-header";
import { GraphqlPlayground } from "@/components/playground/graphql-playground";

export default function DeveloperPlaygroundPage() {
  return (
    <section className="grid gap-4">
      <PageHeader
        title="Playground"
        description="Compose, run, inspect, and reuse authenticated Atom GraphQL requests."
      />
      <GraphqlPlayground />
    </section>
  );
}
