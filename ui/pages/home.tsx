import { PageHeader } from "@atom/ui/page-header";
import { useTenant } from "@/components/app-shell/tenant-provider";
import { Home } from "@/components/home/home";
import { tenantQueryValue } from "@/lib/tenant/context";

export default function HomePage() {
  const { selection } = useTenant();
  return (
    <div className="grid gap-6">
      <PageHeader
        title="Home"
        description={
          tenantQueryValue(selection) ? selection.name : "What is in your app."
        }
      />
      <Home />
    </div>
  );
}
