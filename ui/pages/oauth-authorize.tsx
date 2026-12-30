import { Alert, AlertDescription } from "@atom/ui/alert";
import { Button } from "@atom/ui/button";
import { Checkbox } from "@atom/ui/checkbox";
import { Label } from "@atom/ui/label";
import { Link, useNavigation } from "@atom/ui/navigation";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@atom/ui/select";
import { useMutation, useQuery } from "@tanstack/react-query";
import { Loader2 } from "lucide-react";
import { useEffect, useId, useState } from "react";
import { Navigate } from "react-router";
import { AuthCard } from "@/components/auth/auth-card";
import { Outcome } from "@/components/auth/outcome";
import { signInPath, withNext } from "@/lib/auth/after-sign-in";
import { atomFetch, failure, openSession } from "@/lib/auth/session";
import { scopeText } from "@/lib/oauth";

type Question = {
  app: string;
  /** Whose app it is, when nobody here registered it. */
  host: string | null;
  returns_to: string;
  scopes: string[];
  /** The scopes that cannot be taken out. */
  fixed: string[];
  name: string;
  email: string | null;
  tenants: { id: string; name: string }[];
  sign_in_again: boolean;
};
type Onward = { redirect_to: string };

const ALL = "all";

async function read<T>(response: Response): Promise<T> {
  if (!response.ok) throw await failure(response);
  return response.json();
}

/** Asks a person whether an app may use their account. */
export default function OAuthAuthorizePage() {
  const { pathname, search } = useNavigation();
  const request = search.toString();
  const here = `${pathname}?${request}`;
  const session = useQuery({
    queryKey: ["open-session"],
    queryFn: openSession,
    gcTime: 0,
    staleTime: 0,
  });
  const asked = useQuery({
    queryKey: ["oauth-question", request],
    queryFn: async () =>
      read<Question | Onward>(
        await atomFetch(`/oauth/authorization?${request}`),
      ),
    enabled: Boolean(session.data),
    gcTime: 0,
    retry: false,
    // Asking again may send the person on, while they are still reading.
    staleTime: Number.POSITIVE_INFINITY,
  });
  const onward =
    asked.data && "redirect_to" in asked.data ? asked.data.redirect_to : null;
  useEffect(() => {
    if (onward) window.location.assign(onward);
  }, [onward]);

  if (session.isLoading) return null;
  if (!session.data && !session.error)
    return <Navigate to={signInPath(here)} replace />;
  const error = session.error ?? asked.error;
  if (error)
    return (
      <AuthCard title="This app cannot connect">
        <Outcome
          title="Nothing was shared"
          failed
          next={{ href: "/home", label: "Go to Atom" }}
        >
          {error.message}
        </Outcome>
      </AuthCard>
    );
  if (!asked.data || "redirect_to" in asked.data) return null;
  const again = withNext("/login", here).replace("?", "?reauth=1&");
  if (asked.data.sign_in_again) return <Navigate to={again} replace />;
  return <Ask question={asked.data} request={request} again={again} />;
}

function Ask({
  question,
  request,
  again,
}: {
  question: Question;
  request: string;
  again: string;
}) {
  const { app, host, returns_to, scopes, fixed, tenants } = question;
  const [left, setLeft] = useState(scopes);
  const [tenant, setTenant] = useState(ALL);
  const id = useId();
  const decide = useMutation({
    mutationFn: async (allow: boolean) =>
      read<Onward>(
        await atomFetch("/oauth/authorization", {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({
            query: request,
            allow,
            scopes: left,
            tenant_id: tenant === ALL ? null : tenant,
          }),
        }),
      ),
    onSuccess: ({ redirect_to }) => window.location.assign(redirect_to),
  });
  // Kept while the browser goes there, or a second press would ask again.
  const busy = decide.isPending || decide.isSuccess;
  // Changing includes seeing, so that cannot be taken out alone.
  const implied = (scope: string) => scope === "read" && left.includes("write");
  const onRecords = left.some((s) => !fixed.includes(s) && !isAboutPerson(s));

  return (
    <AuthCard title={`${app} wants to use your account`}>
      <div className="grid gap-5 text-sm">
        <p className="text-center text-muted-foreground">
          You are signed in as{" "}
          <span className="font-medium text-foreground">
            {question.email ?? question.name}
          </span>
          .{" "}
          <Link className="text-link hover:underline" href={again}>
            Not you?
          </Link>
        </p>
        {host ? (
          <Alert>
            <AlertDescription>
              <p>
                Nobody here has checked this app. It is from{" "}
                <strong className="wrap-anywhere">{host}</strong> and gave its
                name itself. Go on only if you know it.
              </p>
            </AlertDescription>
          </Alert>
        ) : null}
        <fieldset className="grid gap-3">
          <legend className="mb-3 font-medium">It will be able to:</legend>
          {scopes.map((scope) => (
            <div key={scope} className="flex items-start gap-3">
              <Checkbox
                id={`${id}-${scope}`}
                checked={left.includes(scope) || implied(scope)}
                disabled={fixed.includes(scope) || implied(scope) || busy}
                onCheckedChange={(on) =>
                  setLeft((now) =>
                    scopes.filter((s) =>
                      s === scope ? on === true : now.includes(s),
                    ),
                  )
                }
              />
              <Label
                className="font-normal leading-snug"
                htmlFor={`${id}-${scope}`}
              >
                {scopeText(scope)}
              </Label>
            </div>
          ))}
        </fieldset>
        {tenants.length > 1 && onRecords ? (
          <div className="grid gap-2">
            <Label htmlFor={`${id}-tenant`}>Where</Label>
            <Select value={tenant} onValueChange={setTenant} disabled={busy}>
              <SelectTrigger id={`${id}-tenant`} className="w-full">
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                <SelectItem value={ALL}>Everywhere you are a member</SelectItem>
                {tenants.map((t) => (
                  <SelectItem key={t.id} value={t.id}>
                    Only in {t.name}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
          </div>
        ) : null}
        {decide.error ? (
          <Alert variant="destructive">
            <AlertDescription>{decide.error.message}</AlertDescription>
          </Alert>
        ) : null}
        <div className="grid grid-cols-2 gap-3">
          <Button
            variant="outline"
            disabled={busy}
            onClick={() => decide.mutate(false)}
          >
            Cancel
          </Button>
          <Button
            disabled={busy || left.length === 0}
            onClick={() => decide.mutate(true)}
          >
            {busy ? <Loader2 className="animate-spin" /> : null}
            Allow
          </Button>
        </div>
        <p className="text-center text-xs text-muted-foreground">
          You go on to{" "}
          <span className="wrap-anywhere font-medium">{place(returns_to)}</span>
          . You can disconnect the app in your profile at any time.
        </p>
      </div>
    </AuthCard>
  );
}

function isAboutPerson(scope: string) {
  return scope === "profile" || scope === "email";
}

/** Where the browser goes on to: a site, or a program on this device. */
function place(to: string) {
  const here = ["localhost", "127.0.0.1", "[::1]"].includes(to);
  return here || to.endsWith(":") ? "a program on this device" : to;
}
