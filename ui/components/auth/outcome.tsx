import { Alert, AlertDescription, AlertTitle } from "@atom/ui/alert";
import { Button } from "@atom/ui/button";
import { Link } from "@atom/ui/navigation";

/** How it went, in an `AuthCard`, and where to go on from there. */
export function Outcome({
  title,
  children,
  failed,
  next,
}: {
  title: string;
  children: React.ReactNode;
  failed?: boolean;
  next: { href: string; label: string };
}) {
  return (
    <div className="grid gap-4">
      <Alert variant={failed ? "destructive" : "default"}>
        <AlertTitle>{title}</AlertTitle>
        <AlertDescription>{children}</AlertDescription>
      </Alert>
      <Button asChild className="w-full">
        <Link href={next.href}>{next.label}</Link>
      </Button>
    </div>
  );
}

/** A page opened without what its link carries. */
export function BrokenLink({
  next,
}: {
  next: { href: string; label: string };
}) {
  return (
    <Outcome title="This link is not complete" failed next={next}>
      Open it again from the email, or copy all of it.
    </Outcome>
  );
}
