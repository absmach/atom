import { PageHeader } from "@atom/ui/page-header";
import { OAuthApps } from "@/components/operations/oauth-apps";

export default function OAuthAppsPage() {
  return (
    <section className="grid gap-4">
      <PageHeader title="Sign-in apps" />
      <OAuthApps />
    </section>
  );
}
