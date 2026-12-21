import type { AppField, AppRecord } from "@atom/records/model";
import { StatusBadge } from "@/components/crud/status-badge";
import { DisplayTimeCell } from "@/components/display-time";

export function FieldValue({
  field,
  record,
  full = false,
}: {
  field: AppField;
  record: AppRecord;
  full?: boolean;
}) {
  const value = record[field.name];
  if (value === null || value === undefined || value === "")
    return <span className="text-muted-foreground">—</span>;

  switch (field.type) {
    case "enum":
      return <StatusBadge value={value} />;
    case "timestamp":
      return (
        <DisplayTimeCell time={new Date(Number(value) * 1000).toISOString()} />
      );
    case "ref":
    case "principal": {
      const name = record[`${field.name}.name`];
      if (name) return <span>{String(name)}</span>;
      return (
        <span className="font-mono text-xs text-muted-foreground">
          {full ? String(value) : `${String(value).slice(0, 8)}…`}
        </span>
      );
    }
  }

  if (typeof value === "object")
    return (
      <pre className="overflow-x-auto font-mono text-xs">
        {JSON.stringify(value, null, 2)}
      </pre>
    );
  return full ? (
    <span className="whitespace-pre-wrap break-words font-mono text-xs">
      {String(value)}
    </span>
  ) : (
    <span className="block max-w-64 truncate">{String(value)}</span>
  );
}
