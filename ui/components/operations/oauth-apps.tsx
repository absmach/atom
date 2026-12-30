import { Alert, AlertDescription, AlertTitle } from "@atom/ui/alert";
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from "@atom/ui/alert-dialog";
import { Badge } from "@atom/ui/badge";
import { Button } from "@atom/ui/button";
import { Checkbox } from "@atom/ui/checkbox";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@atom/ui/dialog";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from "@atom/ui/dropdown-menu";
import { Input } from "@atom/ui/input";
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
import { Textarea } from "@atom/ui/textarea";
import {
  useInfiniteQuery,
  useMutation,
  useQueryClient,
} from "@tanstack/react-query";
import { MoreHorizontal, Plus } from "lucide-react";
import { useId, useState } from "react";
import { toast } from "sonner";
import { CopyableId } from "@/components/copyable-id";
import { graphqlClient } from "@/lib/graphql/client";

type App = {
  id: string;
  clientId: string;
  name: string;
  redirectUris: string[];
  confidential: boolean;
  fromDocument: boolean;
  people: number;
};
type Registered = { client: App; clientSecret: string | null };
type Values = { name: string; redirectUris: string[]; confidential: boolean };

const FIELDS = "id clientId name redirectUris confidential fromDocument people";
const LIST = `query OauthClients($offset: Int!) {
  oauthClients(limit: 100, offset: $offset) { total items { ${FIELDS} } }
}`;
const CREATE = `mutation CreateOauthClient($input: CreateOauthClientInput!) {
  made: createOauthClient(input: $input) { clientSecret client { ${FIELDS} } }
}`;
const UPDATE = `mutation UpdateOauthClient($id: ID!, $input: UpdateOauthClientInput!) {
  updateOauthClient(id: $id, input: $input) { id }
}`;
const ROTATE = `mutation RotateOauthClientSecret($id: ID!) {
  made: rotateOauthClientSecret(id: $id) { clientSecret client { ${FIELDS} } }
}`;
const DELETE = `mutation DeleteOauthClient($id: ID!) { deleteOauthClient(id: $id) }`;

const queryKey = ["operations", "oauth-clients"];

/** What is open over the list. */
type Open =
  | { what: "new" }
  | { what: "edit" | "rotate" | "delete"; app: App }
  | { what: "made"; made: Registered };

/** The apps that people here can let into their account, or sign in to. */
export function OAuthApps() {
  const queryClient = useQueryClient();
  const [open, setOpen] = useState<Open | null>(null);
  const list = useInfiniteQuery({
    queryKey,
    queryFn: async ({ signal, pageParam }) => {
      const variables = { offset: pageParam };
      const page = await graphqlClient<{
        oauthClients: { items: App[]; total: number };
      }>({ query: LIST, variables, signal });
      return page.oauthClients;
    },
    initialPageParam: 0,
    getNextPageParam: ({ items, total }, _, offset) => {
      const next = offset + items.length;
      return items.length > 0 && next < total ? next : undefined;
    },
  });
  const { data, error, isLoading } = list;
  const change = useMutation({
    mutationFn: (request: {
      query: string;
      variables: Record<string, unknown>;
    }) => graphqlClient<{ made?: Registered }>(request),
    onSuccess: ({ made }) => {
      setOpen(made ? { what: "made", made } : null);
      return queryClient.invalidateQueries({ queryKey });
    },
    onError: (error) => toast.error(error.message),
  });
  const close = () => setOpen(null);

  if (isLoading) return <Skeleton className="h-40 w-full" />;
  if (error)
    return (
      <Alert>
        <AlertTitle>Apps are not available</AlertTitle>
        <AlertDescription>{error.message}</AlertDescription>
      </Alert>
    );
  const apps = data?.pages.flatMap((page) => page.items) ?? [];
  return (
    <div className="grid gap-4">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <p className="max-w-prose text-sm text-muted-foreground">
          Apps that people sign in to with their account here, or let use it.
        </p>
        <Button size="sm" onClick={() => setOpen({ what: "new" })}>
          <Plus /> Register an app
        </Button>
      </div>
      <div className="overflow-x-auto rounded-md border">
        <Table>
          <TableHeader>
            <TableRow>
              <TableHead>App</TableHead>
              <TableHead>Client ID</TableHead>
              <TableHead className="text-right">People</TableHead>
              <TableHead className="w-10" />
            </TableRow>
          </TableHeader>
          <TableBody>
            {apps.map((app) => (
              <TableRow key={app.id}>
                <TableCell>
                  <span className="font-medium">{app.name}</span>{" "}
                  {app.fromDocument ? (
                    <Badge variant="outline">not registered here</Badge>
                  ) : null}
                </TableCell>
                <TableCell>
                  <CopyableId id={app.clientId} />
                </TableCell>
                <TableCell className="text-right">{app.people}</TableCell>
                <TableCell>
                  <Actions app={app} onOpen={setOpen} />
                </TableCell>
              </TableRow>
            ))}
            {apps.length === 0 ? (
              <TableRow>
                <TableCell
                  colSpan={4}
                  className="h-24 text-center text-muted-foreground"
                >
                  No app yet.
                </TableCell>
              </TableRow>
            ) : null}
          </TableBody>
        </Table>
      </div>
      {list.hasNextPage ? (
        <Button
          className="justify-self-center"
          size="sm"
          variant="outline"
          disabled={list.isFetchingNextPage}
          onClick={() => list.fetchNextPage()}
        >
          Show more
        </Button>
      ) : null}

      {open?.what === "new" ? (
        <AppForm
          busy={change.isPending}
          onClose={close}
          onSubmit={(input) =>
            change.mutate({ query: CREATE, variables: { input } })
          }
        />
      ) : null}
      {open?.what === "edit" ? (
        <AppForm
          app={open.app}
          busy={change.isPending}
          onClose={close}
          onSubmit={({ name, redirectUris }) =>
            change.mutate({
              query: UPDATE,
              variables: { id: open.app.id, input: { name, redirectUris } },
            })
          }
        />
      ) : null}
      {open?.what === "rotate" ? (
        <Sure
          title={`New secret for ${open.app.name}?`}
          text="The one it has stops working at once. People stay connected."
          yes="Make a new secret"
          onClose={close}
          onYes={() =>
            change.mutate({ query: ROTATE, variables: { id: open.app.id } })
          }
        />
      ) : null}
      {open?.what === "delete" ? (
        <Sure
          title={`Remove ${open.app.name}?`}
          text={
            open.app.fromDocument
              ? "Everybody is disconnected from it. It can ask people again."
              : "Everybody is disconnected from it, and nobody can sign in to it."
          }
          yes="Remove"
          onClose={close}
          onYes={() =>
            change.mutate({ query: DELETE, variables: { id: open.app.id } })
          }
        />
      ) : null}
      {open?.what === "made" ? <Made made={open.made} onClose={close} /> : null}
    </div>
  );
}

function Actions({ app, onOpen }: { app: App; onOpen: (open: Open) => void }) {
  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <Button size="icon" variant="ghost" aria-label={`Change ${app.name}`}>
          <MoreHorizontal />
        </Button>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="end">
        {app.fromDocument ? null : (
          <DropdownMenuItem onSelect={() => onOpen({ what: "edit", app })}>
            Edit
          </DropdownMenuItem>
        )}
        {app.confidential ? (
          <DropdownMenuItem onSelect={() => onOpen({ what: "rotate", app })}>
            New secret
          </DropdownMenuItem>
        ) : null}
        <DropdownMenuItem
          variant="destructive"
          onSelect={() => onOpen({ what: "delete", app })}
        >
          Remove
        </DropdownMenuItem>
      </DropdownMenuContent>
    </DropdownMenu>
  );
}

function AppForm({
  app,
  busy,
  onClose,
  onSubmit,
}: {
  app?: App;
  busy: boolean;
  onClose: () => void;
  onSubmit: (values: Values) => void;
}) {
  const id = useId();
  const [name, setName] = useState(app?.name ?? "");
  const [uris, setUris] = useState(app?.redirectUris.join("\n") ?? "");
  const [confidential, setConfidential] = useState(true);
  const redirectUris = uris.split(/\s+/).filter(Boolean);
  return (
    <Dialog open onOpenChange={(open) => !open && onClose()}>
      <DialogContent>
        <form
          className="grid gap-4"
          onSubmit={(event) => {
            event.preventDefault();
            onSubmit({ name, redirectUris, confidential });
          }}
        >
          <DialogHeader>
            <DialogTitle>
              {app ? `Edit ${app.name}` : "Register an app"}
            </DialogTitle>
            <DialogDescription>
              People see its name when it asks for access.
            </DialogDescription>
          </DialogHeader>
          <div className="grid gap-2">
            <Label htmlFor={`${id}-name`}>Name</Label>
            <Input
              id={`${id}-name`}
              value={name}
              onChange={(e) => setName(e.target.value)}
            />
          </div>
          <div className="grid gap-2">
            <Label htmlFor={`${id}-uris`}>Redirect addresses</Label>
            <Textarea
              id={`${id}-uris`}
              className="font-mono text-xs"
              placeholder="https://app.example.com/callback"
              value={uris}
              onChange={(e) => setUris(e.target.value)}
            />
            <p className="text-xs text-muted-foreground">
              One on each line, exactly as the app sends them.
            </p>
          </div>
          {app ? null : (
            <div className="flex items-start gap-3">
              <Checkbox
                id={`${id}-secret`}
                checked={confidential}
                onCheckedChange={(on) => setConfidential(on === true)}
              />
              <Label
                htmlFor={`${id}-secret`}
                className="font-normal leading-snug"
              >
                It has a server that can keep a secret. Leave this out for an
                app in the browser, on a phone or on a computer.
              </Label>
            </div>
          )}
          <DialogFooter>
            <Button type="button" variant="outline" onClick={onClose}>
              Cancel
            </Button>
            <Button
              type="submit"
              disabled={busy || !name.trim() || redirectUris.length === 0}
            >
              {app ? "Save" : "Register"}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}

/** What the app needs to be told; its secret is shown this once. */
function Made({ made, onClose }: { made: Registered; onClose: () => void }) {
  const { client, clientSecret } = made;
  return (
    <Dialog open onOpenChange={(open) => !open && onClose()}>
      <DialogContent>
        <DialogHeader>
          <DialogTitle>{client.name} is ready</DialogTitle>
          <DialogDescription>
            {clientSecret
              ? "Put these in the app now. The secret is not shown again."
              : "Put this in the app."}
          </DialogDescription>
        </DialogHeader>
        <dl className="grid gap-3 text-sm">
          {[
            ["Issuer", window.location.origin],
            ["Client ID", client.clientId],
            ["Client secret", clientSecret],
          ].map(([label, value]) =>
            value ? (
              <div key={label} className="grid gap-1">
                <dt className="font-medium">{label}</dt>
                <dd>
                  <CopyableId id={value} />
                </dd>
              </div>
            ) : null,
          )}
        </dl>
        <DialogFooter>
          <Button onClick={onClose}>Done</Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}

function Sure({
  title,
  text,
  yes,
  onClose,
  onYes,
}: {
  title: string;
  text: string;
  yes: string;
  onClose: () => void;
  onYes: () => void;
}) {
  return (
    <AlertDialog open onOpenChange={(open) => !open && onClose()}>
      <AlertDialogContent>
        <AlertDialogHeader>
          <AlertDialogTitle>{title}</AlertDialogTitle>
          <AlertDialogDescription>{text}</AlertDialogDescription>
        </AlertDialogHeader>
        <AlertDialogFooter>
          <AlertDialogCancel>Cancel</AlertDialogCancel>
          <AlertDialogAction onClick={onYes}>{yes}</AlertDialogAction>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  );
}
