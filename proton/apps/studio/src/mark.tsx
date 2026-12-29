import { cn } from "@atom/ui/cn";

/** Studio's mark. It turns while an agent works, and rests where it is once
 * the agent stops. It turns about the middle of the knot, which is not quite
 * the middle of the picture: `translate(16 5)` of 400 in the SVG. */
export function Mark({
  id,
  turning,
  className,
}: {
  id?: string;
  turning?: boolean;
  className?: string;
}) {
  return (
    <img
      id={id}
      src="/atom-studio.svg"
      alt=""
      className={cn(
        "size-6 shrink-0",
        turning !== undefined &&
          "origin-[54%_51.25%] animate-[spin_4s_linear_infinite] motion-reduce:animate-none",
        turning === false && "[animation-play-state:paused]",
        className,
      )}
    />
  );
}
