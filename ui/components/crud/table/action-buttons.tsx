import { Button } from "@atom/ui/button";
import type { ReactNode } from "react";
import type {
  ENTITY_STATUS_MUTATIONS,
  TENANT_STATUS_MUTATIONS,
} from "@/components/crud/table/constants";
import type { Row } from "@/components/crud/table/types";

const TONES = {
  link: "border-ring/50 text-link hover:bg-tint hover:text-link",
  amber:
    "border-amber-500/50 text-amber-600 hover:bg-amber-500/10 hover:text-amber-600 dark:border-amber-500/40 dark:text-amber-400",
  green:
    "border-green-500/50 text-green-600 hover:bg-green-500/10 hover:text-green-600 dark:border-green-500/40 dark:text-green-400",
  red: "border-red-500/50 text-red-600 hover:bg-red-500/10 hover:text-red-600 dark:border-red-500/40 dark:text-red-400",
};

function ActionButton({
  children,
  disabled,
  onClick,
  tone,
}: {
  children: ReactNode;
  disabled?: boolean;
  onClick: () => void;
  tone?: keyof typeof TONES;
}) {
  return (
    <Button
      className={tone && TONES[tone]}
      disabled={disabled}
      onClick={onClick}
      size="sm"
      variant="outline"
    >
      {children}
    </Button>
  );
}

type ActionButtonsProps<Action> = {
  isDestroyPending: boolean;
  isPending: boolean;
  onDelete: () => void;
  onEdit: () => void;
  onStatusChange: (action: Action) => void;
  row: Row;
};

export function TenantActionButtons({
  isDestroyPending,
  isPending,
  onDelete,
  onEdit,
  onStatusChange,
  row,
}: ActionButtonsProps<keyof typeof TENANT_STATUS_MUTATIONS>) {
  const status = String(row.status ?? "");

  return (
    <>
      <ActionButton onClick={onEdit}>Edit</ActionButton>
      {status === "active" ? (
        <>
          <ActionButton
            disabled={isPending}
            onClick={() => onStatusChange("freeze")}
            tone="link"
          >
            Freeze
          </ActionButton>
          <ActionButton
            disabled={isPending}
            onClick={() => onStatusChange("disable")}
            tone="amber"
          >
            Disable
          </ActionButton>
        </>
      ) : status === "deleted" ? null : (
        <ActionButton
          disabled={isPending}
          onClick={() => onStatusChange("enable")}
          tone="green"
        >
          Enable
        </ActionButton>
      )}
      {status === "deleted" ? null : (
        <ActionButton disabled={isDestroyPending} onClick={onDelete} tone="red">
          Delete
        </ActionButton>
      )}
    </>
  );
}

export function EntityActionButtons({
  isDestroyPending,
  isPending,
  onDelete,
  onEdit,
  onStatusChange,
  row,
}: ActionButtonsProps<keyof typeof ENTITY_STATUS_MUTATIONS>) {
  const active = row.status === "active";
  return (
    <>
      <ActionButton onClick={onEdit}>Edit</ActionButton>
      <ActionButton
        disabled={isPending}
        onClick={() => onStatusChange(active ? "disable" : "enable")}
        tone={active ? "amber" : "green"}
      >
        {active ? "Disable" : "Enable"}
      </ActionButton>
      <ActionButton disabled={isDestroyPending} onClick={onDelete} tone="red">
        Delete
      </ActionButton>
    </>
  );
}
