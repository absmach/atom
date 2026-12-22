import { cn } from "@atom/ui/cn";
import {
  Check,
  CircleDashed,
  CircleHelp,
  type LucideIcon,
  Minus,
  X,
} from "lucide-react";

/** How something stands. Its color always comes with an icon and words. */
export type Status = "good" | "bad" | "wait" | "none" | "quiet";

const ICONS: Record<Status, LucideIcon> = {
  good: Check,
  bad: X,
  wait: CircleHelp,
  none: Minus,
  quiet: CircleDashed,
};
export const TEXT: Record<Status, string> = {
  good: "text-emerald-700 dark:text-emerald-400",
  bad: "text-destructive",
  wait: "text-amber-700 dark:text-amber-400",
  none: "text-muted-foreground",
  quiet: "text-muted-foreground",
};
const SOFT: Record<Status, string> = {
  good: "bg-emerald-500/12",
  bad: "bg-destructive/12",
  wait: "bg-amber-500/14",
  none: "bg-muted",
  quiet: "bg-muted",
};
export const FILL: Record<Status, string> = {
  good: "bg-emerald-500",
  bad: "bg-destructive",
  wait: "bg-amber-500",
  none: "bg-muted-foreground/40",
  quiet: "bg-muted-foreground/40",
};

/** The icon alone, for a row that says the rest. */
export function StatusIcon({
  status,
  label,
  className,
}: {
  status: Status;
  label?: string;
  className?: string;
}) {
  const Icon = ICONS[status];
  return (
    <Icon
      aria-label={label}
      aria-hidden={label ? undefined : true}
      className={cn("size-4 shrink-0", TEXT[status], className)}
    />
  );
}

export function StatusChip({
  status,
  children,
}: {
  status: Status;
  children: React.ReactNode;
}) {
  return (
    <span
      className={cn(
        "inline-flex items-center gap-1 rounded-md px-1.5 py-0.5 text-xs font-medium",
        SOFT[status],
        TEXT[status],
      )}
    >
      <StatusIcon status={status} className="size-3" />
      {children}
    </span>
  );
}
