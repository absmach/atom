import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
  AlertDialogTrigger,
} from "@atom/ui/alert-dialog";
import { Button } from "@atom/ui/button";
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from "@atom/ui/card";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { toast } from "sonner";
import { DisplayTimeCell } from "@/components/display-time";
import { LoadProblem } from "@/components/load-problem";
import { graphqlClient } from "@/lib/graphql/client";

type Connection = {
  credentialId: string;
  name: string;
  description: string | null;
  scopes: { action: string; tenantId: string | null }[];
  createdAt: string;
  lastUsedAt: string | null;
};

const CONNECTIONS_QUERY = `
  query ConnectedApps($offset: Int!) {
    accessTokens(
      status: "active"
      connected: true
      limit: 100
      offset: $offset
    ) {
      total
      items {
        credentialId
        name
        description
        scopes { action tenantId }
        createdAt
        lastUsedAt
      }
    }
  }
`;

const DISCONNECT_MUTATION = `
  mutation DisconnectApp($credentialId: ID!) {
    revokeAccessToken(credentialId: $credentialId)
  }
`;

/** What the app may do, of the many models it may do it on. */
function mayDo({ scopes }: Connection) {
  if (scopes.length === 0) return "Signs you in";
  const reads = scopes.every((s) => s.action === "read");
  const one = scopes[0]?.tenantId;
  return `${reads ? "Reads" : "Reads and changes"} your records${
    one ? " in one tenant" : ""
  }`;
}

/** Every one of them: what is not listed could not be disconnected. */
async function connections(signal: AbortSignal) {
  const all: Connection[] = [];
  for (;;) {
    const { accessTokens } = await graphqlClient<{
      accessTokens: { items: Connection[]; total: number };
    }>({
      query: CONNECTIONS_QUERY,
      variables: { offset: all.length },
      signal,
    });
    all.push(...accessTokens.items);
    if (accessTokens.items.length === 0 || all.length >= accessTokens.total)
      return all;
  }
}

/** The apps the caller let in, each with a way out; nothing without any. */
export function ConnectedApps() {
  const queryClient = useQueryClient();
  const queryKey = ["connected-apps"];
  const { data: apps = [], error } = useQuery({
    queryKey,
    queryFn: ({ signal }) => connections(signal),
  });
  const disconnect = useMutation({
    mutationFn: ({ credentialId }: Connection) =>
      graphqlClient({
        query: DISCONNECT_MUTATION,
        variables: { credentialId },
      }),
    onSuccess: (_, { name }) => {
      toast.success(`${name} is disconnected`);
      return queryClient.invalidateQueries({ queryKey });
    },
    onError: (error) => toast.error(error.message),
  });
  if (error) return <LoadProblem what="Connected apps" error={error} />;
  if (apps.length === 0) return null;
  return (
    <Card>
      <CardHeader>
        <CardTitle>Connected apps</CardTitle>
        <CardDescription>
          Apps and agents you let use your account.
        </CardDescription>
      </CardHeader>
      <CardContent>
        <ul className="divide-y text-sm">
          {apps.map((app) => (
            <li
              key={app.credentialId}
              className="flex flex-wrap items-center justify-between gap-3 py-3"
            >
              <div className="min-w-0 space-y-1">
                <p className="truncate font-medium">{app.name}</p>
                <p className="text-muted-foreground">
                  {mayDo(app)}
                  {app.description ? ` · ${app.description}` : null}
                </p>
                <p className="text-xs text-muted-foreground">
                  Connected <DisplayTimeCell time={app.createdAt} />
                  {app.lastUsedAt ? (
                    <>
                      {" · Last used "}
                      <DisplayTimeCell time={app.lastUsedAt} />
                    </>
                  ) : null}
                </p>
              </div>
              <Disconnect
                name={app.name}
                disabled={disconnect.isPending}
                onConfirm={() => disconnect.mutate(app)}
              />
            </li>
          ))}
        </ul>
      </CardContent>
    </Card>
  );
}

function Disconnect({
  name,
  disabled,
  onConfirm,
}: {
  name: string;
  disabled: boolean;
  onConfirm: () => void;
}) {
  return (
    <AlertDialog>
      <AlertDialogTrigger asChild>
        <Button
          size="sm"
          variant="outline"
          disabled={disabled}
          aria-label={`Disconnect ${name}`}
        >
          Disconnect
        </Button>
      </AlertDialogTrigger>
      <AlertDialogContent>
        <AlertDialogHeader>
          <AlertDialogTitle>Disconnect {name}?</AlertDialogTitle>
          <AlertDialogDescription>
            It stops working with your account at once. It can ask you again.
          </AlertDialogDescription>
        </AlertDialogHeader>
        <AlertDialogFooter>
          <AlertDialogCancel>Cancel</AlertDialogCancel>
          <AlertDialogAction onClick={onConfirm}>Disconnect</AlertDialogAction>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  );
}
