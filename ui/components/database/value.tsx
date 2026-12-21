import Link from "next/link";
import { shortId } from "@/lib/database";

export function recordHref(table: string, column: string, value: string) {
  return `/database?${new URLSearchParams({ table, column, value })}`;
}

/** A value of a row: a link to the record when it names one. */
export function Value({
  value,
  to,
  named,
}: {
  value: string | null;
  to: string | null;
  named?: { table: string; label: string };
}) {
  if (value === null)
    return <span className="text-muted-foreground/70 italic">null</span>;
  if (to) {
    return (
      <Link
        href={recordHref(named?.table ?? to, "id", value)}
        title={value}
        className="text-primary hover:underline dark:text-chart-2"
        onClick={(e) => e.stopPropagation()}
      >
        {named?.label ?? shortId(value)}
      </Link>
    );
  }
  return value;
}
