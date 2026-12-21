import { Atom } from "lucide-react";
import { cn } from "@/lib/utils";

/** Atom's mark: an atom on the colours of the family. */
export function BrandMark({ className }: { className?: string }) {
  return (
    <span
      aria-hidden="true"
      className={cn(
        "flex size-8 shrink-0 items-center justify-center rounded-lg bg-linear-to-tr from-[#4530d4] to-[#8071ff] text-white shadow-sm",
        className,
      )}
    >
      <Atom className="size-5" />
    </span>
  );
}
