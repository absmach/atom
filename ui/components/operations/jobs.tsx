import { Alert, AlertDescription, AlertTitle } from "@atom/ui/alert";
import { Badge } from "@atom/ui/badge";
import { Button } from "@atom/ui/button";
import { Checkbox } from "@atom/ui/checkbox";
import { Label } from "@atom/ui/label";
import { Skeleton } from "@atom/ui/skeleton";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@atom/ui/table";
import {
  keepPreviousData,
  useMutation,
  useQuery,
  useQueryClient,
} from "@tanstack/react-query";
import { AlertTriangle, RotateCw } from "lucide-react";
import * as React from "react";
import { toast } from "sonner";
import { CopyableId } from "@/components/copyable-id";
import { type Job, listJobs, retryJob } from "@/lib/jobs";

const PAGE = 50;

/** The app's jobs that wait, run or failed, with a way to run one again. */
export function Jobs() {
  const [failed, setFailed] = React.useState(false);
  const [offset, setOffset] = React.useState(0);
  const { data, error } = useQuery({
    queryKey: ["operations", "jobs", failed, offset],
    // One more than is shown says whether there is a next page.
    queryFn: ({ signal }) =>
      listJobs(
        { failed: failed || undefined, limit: PAGE + 1, offset },
        signal,
      ),
    placeholderData: keepPreviousData,
    refetchInterval: 5000,
    retry: false,
  });
  if (error)
    return (
      <Alert variant="destructive">
        <AlertTriangle />
        <AlertTitle>Jobs unavailable</AlertTitle>
        <AlertDescription>{error.message}</AlertDescription>
      </Alert>
    );
  if (!data) return <Skeleton className="h-40" />;
  return (
    <div className="grid gap-4">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <p className="text-sm text-muted-foreground">
          What the app does by itself. Jobs that are done are in the audit log.
        </p>
        <div className="flex items-center gap-2">
          <Checkbox
            id="jobs-failed"
            checked={failed}
            onCheckedChange={(on) => {
              setFailed(on === true);
              setOffset(0);
            }}
          />
          <Label htmlFor="jobs-failed">Only failed</Label>
        </div>
      </div>
      {data.length === 0 ? (
        <p className="rounded-md border p-8 text-center text-sm text-muted-foreground">
          {failed ? "No job has failed." : "No jobs wait."}
        </p>
      ) : (
        <div className="overflow-x-auto rounded-md border">
          <Table>
            <TableHeader>
              <TableRow>
                <TableHead>Job</TableHead>
                <TableHead>Record</TableHead>
                <TableHead className="w-full min-w-64">State</TableHead>
                <TableHead>
                  <span className="sr-only">Actions</span>
                </TableHead>
              </TableRow>
            </TableHeader>
            <TableBody>
              {data.slice(0, PAGE).map((of) => (
                <Row key={`${of.job} ${of.id}`} of={of} />
              ))}
            </TableBody>
          </Table>
        </div>
      )}
      {offset > 0 || data.length > PAGE ? (
        <div className="flex justify-end gap-2">
          <Button
            size="sm"
            variant="outline"
            disabled={offset === 0}
            onClick={() => setOffset(offset - PAGE)}
          >
            Previous
          </Button>
          <Button
            size="sm"
            variant="outline"
            disabled={data.length <= PAGE}
            onClick={() => setOffset(offset + PAGE)}
          >
            Next
          </Button>
        </div>
      ) : null}
    </div>
  );
}

function Row({ of }: { of: Job }) {
  const queryClient = useQueryClient();
  const due = new Date(of.due_at);
  const retry = useMutation({
    mutationFn: () => retryJob(of),
    onSuccess: async () => {
      await queryClient.invalidateQueries({ queryKey: ["operations", "jobs"] });
      toast.success(`${of.job} runs again`);
    },
    onError: (error) => toast.error(error.message),
  });
  return (
    <TableRow>
      <TableCell className="align-top">
        <p className="font-medium">{of.job}</p>
        <p className="text-muted-foreground">
          {of.declared
            ? (of.operation ?? "For a server of the app's own")
            : "The app does not declare it any more"}
        </p>
      </TableCell>
      <TableCell className="align-top">
        {of.id ? <CopyableId id={of.id} /> : "In each tenant"}
      </TableCell>
      <TableCell className="whitespace-normal align-top">
        <Badge variant={of.state === "failed" ? "destructive" : "secondary"}>
          {of.state}
        </Badge>{" "}
        <span className="text-muted-foreground">
          {of.state === "waiting"
            ? `${due > new Date() ? "until" : "since"} ${due.toLocaleString()}`
            : null}
          {of.attempts > 1 ? ` ${of.attempts} attempts` : null}
        </span>
        {of.error ? <p className="mt-1 break-words">{of.error}</p> : null}
      </TableCell>
      <TableCell className="text-right align-top">
        {of.state === "failed" && of.declared ? (
          <Button
            size="sm"
            variant="outline"
            disabled={retry.isPending}
            aria-label={`Run ${of.job} again`}
            onClick={() => retry.mutate()}
          >
            <RotateCw /> Run again
          </Button>
        ) : null}
      </TableCell>
    </TableRow>
  );
}
