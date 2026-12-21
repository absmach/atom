import { Alert, AlertDescription, AlertTitle } from "@atom/ui/alert";
import { Button } from "@atom/ui/button";
import { Database, SearchX, ShieldX } from "lucide-react";
import { isForbiddenError } from "@/lib/graphql/client";

/** Why `what` is not here: the caller may not read it, or loading it failed. */
export function LoadProblem({
  what,
  error,
  retry,
}: {
  what: string;
  error: Error;
  retry?: () => void;
}) {
  const denied = isForbiddenError(error);
  return (
    <Alert variant="destructive">
      {denied ? (
        <ShieldX className="size-4" />
      ) : (
        <Database className="size-4" />
      )}
      <AlertTitle>
        {denied ? "Access denied" : `${what} could not be loaded`}
      </AlertTitle>
      <AlertDescription className="grid justify-items-start gap-2">
        {denied
          ? `This session does not have permission to read ${what}.`
          : error.message}
        {retry && !denied ? (
          <Button size="sm" variant="outline" onClick={retry}>
            Try again
          </Button>
        ) : null}
      </AlertDescription>
    </Alert>
  );
}

/** The address names a `what` that is not there, or not for this caller. */
export function NotFound({ what }: { what: string }) {
  return (
    <Alert>
      <SearchX className="size-4" />
      <AlertTitle>No such {what}</AlertTitle>
      <AlertDescription>
        It does not exist, or it is not one you may see.
      </AlertDescription>
    </Alert>
  );
}
