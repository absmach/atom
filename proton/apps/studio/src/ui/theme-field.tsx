import { toHex } from "@atom/canvas/colour";
import { Live } from "./live";

export type Variable = {
  name: string;
  value: string;
  kind: "colour" | "length" | "font" | "other";
};

/** One variable of the theme, by its name. */
export function Field({
  of: { name, value, kind },
  onTry,
  onKeep,
}: {
  of: Variable;
  onTry: (value: string | null) => void;
  onKeep: (value: string) => void;
}) {
  const label = name.replace(/^--(look-|color-)?/, "").replaceAll("-", " ");
  const size = /^(-?[\d.]+)(px|rem|em)$/.exec(value);
  const hex = kind === "colour" ? toHex(value) : null;
  const unit = size?.[2] ?? "";
  return (
    // biome-ignore lint/a11y/noLabelWithoutControl: the field in it
    <label className="flex min-h-8 items-center gap-2" title={name}>
      <span className="min-w-0 grow truncate first-letter:uppercase">
        {label}
      </span>
      {hex ? (
        <>
          <code className="text-xs text-muted-foreground">{hex}</code>
          <Live
            type="color"
            aria-label={label}
            className="h-8 w-12 cursor-pointer p-1"
            value={hex}
            onTry={onTry}
            onKeep={onKeep}
          />
        </>
      ) : size ? (
        <>
          <Live
            type="number"
            aria-label={label}
            className="h-8 w-24"
            step={unit === "px" ? 1 : 0.0625}
            value={size[1]}
            onTry={(v) => onTry(v && v + unit)}
            onKeep={(v) => onKeep(v + unit)}
          />
          <span className="w-7 text-muted-foreground">{unit}</span>
        </>
      ) : (
        // One that can be seen through, which a picker has not.
        <>
          <code className="truncate text-xs text-muted-foreground">
            {value}
          </code>
          <span
            aria-hidden
            className="h-8 w-12 shrink-0 rounded-md border"
            style={{ background: value }}
          />
        </>
      )}
    </label>
  );
}
