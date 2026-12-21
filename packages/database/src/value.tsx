import { Link } from "@atom/ui/navigation";
import { tableHref, useDatabase } from "./client";
import { shortId } from "./sql";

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
  const { path } = useDatabase();
  if (value === null)
    return <span className="text-muted-foreground/70 italic">null</span>;
  if (to) {
    return (
      <Link
        href={tableHref(path, named?.table ?? to, { column: "id", value })}
        title={value}
        className="text-link hover:underline"
        onClick={(e) => e.stopPropagation()}
      >
        {named?.label ?? shortId(value)}
      </Link>
    );
  }
  return value;
}
