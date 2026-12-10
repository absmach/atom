import { DetailFields } from "@/components/crud/table/detail-fields";
import type { Row } from "@/components/crud/table/types";
import { EntityAuditLog } from "@/components/entities/entity-audit-log";
import { EntityCredentials } from "@/components/entities/entity-credentials";
import { EntityInspectDetails } from "@/components/entities/entity-inspect-details";
import { ProfileInspectDetails } from "@/components/profiles/profile-inspect-details";
import { TenantMembersPanel } from "@/components/tenants/tenant-members-panel";
import { Button } from "@/components/ui/button";
import {
  Sheet,
  SheetContent,
  SheetDescription,
  SheetHeader,
  SheetTitle,
} from "@/components/ui/sheet";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import type { CrudResource } from "@/lib/crud/resources";

export function CrudInspectSheet({
  inspected,
  onClose,
  resource,
}: {
  inspected: Row | null;
  onClose: () => void;
  resource: CrudResource;
}) {
  return (
    <Sheet
      open={Boolean(inspected)}
      onOpenChange={(nextOpen) => {
        if (!nextOpen) onClose();
      }}
    >
      <SheetContent
        className={
          usesWideInspectSheet(resource.key)
            ? "w-full overflow-y-auto sm:w-[min(90vw,64rem)]! sm:max-w-2xl!"
            : "w-full overflow-y-auto sm:max-w-xl"
        }
      >
        <SheetHeader>
          <SheetTitle>
            {resource.key === "action-applicability"
              ? "Inspect Action Applicability"
              : `Inspect ${String(inspected?.name ?? inspected?.displayName ?? inspected?.id ?? "")}`}
          </SheetTitle>
          <SheetDescription>
            Detail view for this {resource.title.toLowerCase()} item.
          </SheetDescription>
        </SheetHeader>
        <div className="grid min-w-0 gap-3 px-4 pb-4">
          <InspectBody inspected={inspected} resourceKey={resource.key} />
          <Button onClick={onClose} variant="outline">
            Close
          </Button>
        </div>
      </SheetContent>
    </Sheet>
  );
}

function InspectBody({
  inspected,
  resourceKey,
}: {
  inspected: Row | null;
  resourceKey: string;
}) {
  if (resourceKey === "profiles") {
    return <ProfileInspectDetails row={inspected} />;
  }
  if (resourceKey === "tenants") {
    return (
      <Tabs defaultValue="details">
        <TabsList className="mb-4">
          <TabsTrigger value="details">Details</TabsTrigger>
          <TabsTrigger value="members">Members</TabsTrigger>
        </TabsList>
        <TabsContent value="details" className="grid gap-3">
          <DetailFields row={inspected} />
        </TabsContent>
        <TabsContent value="members">
          {inspected?.id ? (
            <TenantMembersPanel tenantId={String(inspected.id)} />
          ) : null}
        </TabsContent>
      </Tabs>
    );
  }
  if (resourceKey === "entities") {
    return (
      <Tabs defaultValue="details">
        <TabsList className="mb-4">
          <TabsTrigger value="details">Details</TabsTrigger>
          <TabsTrigger value="audit">Audit Logs</TabsTrigger>
        </TabsList>
        <TabsContent value="details" className="grid gap-3">
          <EntityInspectDetails row={inspected} />
          {inspected?.id ? (
            <EntityCredentials
              entityId={String(inspected.id)}
              entityKind={
                typeof inspected.kind === "string" ? inspected.kind : undefined
              }
            />
          ) : null}
        </TabsContent>
        <TabsContent value="audit">
          {inspected?.id ? (
            <EntityAuditLog entityId={String(inspected.id)} />
          ) : null}
        </TabsContent>
      </Tabs>
    );
  }
  return <DetailFields row={inspected} />;
}

function usesWideInspectSheet(resourceKey: string) {
  return ["profiles", "tenants", "entities"].includes(resourceKey);
}
