import { toast } from "sonner";

export function copy(text: string, said = "Copied") {
  navigator.clipboard.writeText(text).then(
    () => toast.success(said),
    () => toast.error("The clipboard is not available"),
  );
}
