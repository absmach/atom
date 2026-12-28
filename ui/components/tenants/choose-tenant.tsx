import { Button } from "@atom/ui/button";
import { Building2, ChevronsUpDown } from "lucide-react";
import { useTenant } from "@/components/app-shell/tenant-provider";
import { TenantPicker } from "@/components/tenants/tenant-picker";

/** In the place of records that belong to one of several tenants. */
export function ChooseTenant() {
  const { selection, setTenant } = useTenant();
  return (
    <div className="flex flex-col items-center gap-3 rounded-xl border border-dashed px-4 py-12 text-center">
      <Building2 className="size-6 text-muted-foreground" />
      <p className="text-sm text-muted-foreground">
        Each tenant has records of its own. Whose do you want to see?
      </p>
      <TenantPicker
        value={selection.id}
        onChange={(id, { label }) => setTenant({ id, name: label })}
        trigger={
          <Button variant="outline">
            Choose a tenant <ChevronsUpDown />
          </Button>
        }
      />
    </div>
  );
}
