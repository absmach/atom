import { Button } from "@atom/ui/button";
import { useMutation } from "@tanstack/react-query";
import { Loader2 } from "lucide-react";
import { Outcome } from "@/components/auth/outcome";

type Next = { href: string; label: string };

/**
 * Does what an email's link is for once the person says so: mail scanners
 * open links too, and one works a single time.
 */
export function Confirm({
  question,
  submit,
  act,
  done,
  failed,
}: {
  question: string;
  submit: string;
  act: () => Promise<unknown>;
  done: { title: string; text: string; next: Next };
  failed: { title: string; next: Next };
}) {
  const { mutate, isPending, isSuccess, error } = useMutation({
    mutationFn: act,
  });
  if (isSuccess)
    return (
      <Outcome title={done.title} next={done.next}>
        {done.text}
      </Outcome>
    );
  if (error)
    return (
      <Outcome title={failed.title} failed next={failed.next}>
        {error.message}
      </Outcome>
    );
  return (
    <div className="grid gap-4">
      <p className="text-center text-sm text-muted-foreground">{question}</p>
      <Button disabled={isPending} onClick={() => mutate()}>
        {isPending ? <Loader2 className="animate-spin" /> : null}
        {submit}
      </Button>
    </div>
  );
}
