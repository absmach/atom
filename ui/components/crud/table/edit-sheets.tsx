import {
  entityFormInitialValues,
  profileFormInitialValues,
  tenantFormInitialValues,
} from "@/components/crud/table/initial-values";
import type { Row } from "@/components/crud/table/types";
import { EntityCreateForm } from "@/components/entities/entity-create-form";
import { ProfileEditForm } from "@/components/profiles/profile-edit-form";
import { TenantCreateForm } from "@/components/tenants/tenant-create-form";
import {
  Sheet,
  SheetContent,
  SheetDescription,
  SheetHeader,
  SheetTitle,
} from "@/components/ui/sheet";

export type EditingRows = {
  tenant: Row | null;
  entity: Row | null;
  profile: Row | null;
};

export type EditingSetters = {
  setTenant: (row: Row | null) => void;
  setEntity: (row: Row | null) => void;
  setProfile: (row: Row | null) => void;
};

export function CrudEditSheets({
  editing,
  onRefresh,
  setters,
}: {
  editing: EditingRows;
  onRefresh: () => void;
  setters: EditingSetters;
}) {
  return (
    <>
      <Sheet
        open={Boolean(editing.tenant)}
        onOpenChange={(nextOpen) => {
          if (!nextOpen) setters.setTenant(null);
        }}
      >
        <SheetContent className="w-full overflow-y-auto sm:w-[min(90vw,64rem)]! sm:max-w-2xl!">
          <SheetHeader>
            <SheetTitle>
              {`Edit ${String(editing.tenant?.name ?? editing.tenant?.id ?? "tenant")}`}
            </SheetTitle>
            <SheetDescription>
              Update tenant basics, tags, and attributes.
            </SheetDescription>
          </SheetHeader>
          <div className="px-4 pb-4">
            {editing.tenant ? (
              <TenantCreateForm
                key={String(editing.tenant.id)}
                tenant={tenantFormInitialValues(editing.tenant)}
                onCancel={() => setters.setTenant(null)}
                onCreated={() => {
                  setters.setTenant(null);
                  onRefresh();
                }}
              />
            ) : null}
          </div>
        </SheetContent>
      </Sheet>

      <Sheet
        open={Boolean(editing.entity)}
        onOpenChange={(nextOpen) => {
          if (!nextOpen) setters.setEntity(null);
        }}
      >
        <SheetContent className="w-full overflow-y-auto sm:w-[min(90vw,64rem)]! sm:max-w-2xl!">
          <SheetHeader>
            <SheetTitle>
              {`Edit ${String(editing.entity?.name ?? editing.entity?.id ?? "entity")}`}
            </SheetTitle>
            <SheetDescription>
              Update this entity&apos;s details, profile, and attributes.
            </SheetDescription>
          </SheetHeader>
          <div className="px-4 pb-4">
            {editing.entity ? (
              <EntityCreateForm
                key={String(editing.entity.id)}
                entity={entityFormInitialValues(editing.entity)}
                onCancel={() => setters.setEntity(null)}
                onCreated={() => {
                  setters.setEntity(null);
                  onRefresh();
                }}
              />
            ) : null}
          </div>
        </SheetContent>
      </Sheet>

      <Sheet
        open={Boolean(editing.profile)}
        onOpenChange={(nextOpen) => {
          if (!nextOpen) setters.setProfile(null);
        }}
      >
        <SheetContent className="w-full overflow-y-auto sm:w-[min(90vw,64rem)]! sm:max-w-3xl!">
          <SheetHeader>
            <SheetTitle>
              {`Edit ${String(editing.profile?.displayName ?? editing.profile?.id ?? "profile")}`}
            </SheetTitle>
            <SheetDescription>
              Update this profile&apos;s display name, description, and status.
            </SheetDescription>
          </SheetHeader>
          <div className="px-4 pb-4">
            {editing.profile ? (
              <ProfileEditForm
                key={String(editing.profile.id)}
                profile={profileFormInitialValues(editing.profile)}
                onCancel={() => setters.setProfile(null)}
                onSaved={() => {
                  setters.setProfile(null);
                  onRefresh();
                }}
              />
            ) : null}
          </div>
        </SheetContent>
      </Sheet>
    </>
  );
}
