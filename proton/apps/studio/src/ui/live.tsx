import { Input } from "@atom/ui/input";
import * as React from "react";

/** A field that shows a value as it is dragged or stepped, and keeps it once
 * it is let go or left. What was tried and is not kept is taken back: null. */
export function Live({
  value,
  onTry,
  onKeep,
  ...props
}: {
  value: string;
  onTry: (value: string | null) => void;
  onKeep: (value: string) => void;
} & Omit<React.ComponentProps<"input">, "value" | "onChange">) {
  const at = React.useRef<HTMLInputElement>(null);
  const [mine, setMine] = React.useState<string | null>(null);
  const [was, setWas] = React.useState(value);
  if (was !== value) {
    setWas(value);
    setMine(null);
  }
  // React's `onChange` is of each step; the browser's own is of the last.
  const keep = React.useEffectEvent(() => {
    const now = at.current?.value ?? "";
    if (now && now !== value) onKeep(now);
    else onTry(null);
    setMine(null);
  });
  // biome-ignore lint/correctness/useExhaustiveDependencies: an effect event is never one
  React.useEffect(() => {
    const e = at.current;
    e?.addEventListener("change", keep);
    return () => e?.removeEventListener("change", keep);
  }, []);
  return (
    <Input
      ref={at}
      {...props}
      value={mine ?? value}
      onChange={(e) => {
        setMine(e.target.value);
        onTry(e.target.value || null);
      }}
      onKeyDown={(e) => {
        if (e.key === "Enter") e.currentTarget.blur();
      }}
    />
  );
}
