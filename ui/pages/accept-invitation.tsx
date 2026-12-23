import { useNavigation } from "@atom/ui/navigation";
import { useQuery } from "@tanstack/react-query";
import { Navigate } from "react-router";
import { AuthCard } from "@/components/auth/auth-card";
import { Confirm } from "@/components/auth/confirm";
import { BrokenLink } from "@/components/auth/outcome";
import { signInPath } from "@/lib/auth/after-sign-in";
import { atomFetch, failure, openSession } from "@/lib/auth/session";

const onward = { href: "/dashboard", label: "Go on to Atom" };

async function accept(token: string) {
  const response = await atomFetch("/invitations/accept", {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ token }),
  });
  if (!response.ok) throw await failure(response);
}

/** Where an invitation's email leads: signed in, the person joins. */
export default function AcceptInvitationPage() {
  const { pathname, search } = useNavigation();
  const token = search.get("token");
  const session = useQuery({
    queryKey: ["open-session"],
    queryFn: openSession,
    enabled: token !== null,
    gcTime: 0,
    staleTime: 0,
  });
  if (session.isLoading) return null;
  if (token && !session.data && !session.error)
    return <Navigate to={signInPath(`${pathname}?${search}`)} replace />;

  return (
    <AuthCard title="You are invited">
      {token ? (
        <Confirm
          question="Join with the account you are signed in with?"
          submit="Accept invitation"
          act={() => accept(token)}
          done={{
            title: "You have joined",
            text: "What you may see there is waiting for you.",
            next: onward,
          }}
          failed={{ title: "Unable to accept", next: onward }}
        />
      ) : (
        <BrokenLink next={onward} />
      )}
    </AuthCard>
  );
}
