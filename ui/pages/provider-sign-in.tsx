import { useNavigation } from "@atom/ui/navigation";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect } from "react";
import { AuthCard } from "@/components/auth/auth-card";
import { Outcome } from "@/components/auth/outcome";
import { afterSignIn } from "@/lib/auth/after-sign-in";
import { finishSignIn } from "@/lib/auth/provider";

/** Where a provider, such as Google, sends people back to. */
export default function ProviderSignInPage() {
  const { search, navigate } = useNavigation();
  const queryClient = useQueryClient();
  const [code, refused] = [search.get("code"), search.get("error")];
  const next = afterSignIn(search.get("return_to"));
  // The code works a single time: asked for once, however often this renders.
  const { isSuccess, error } = useQuery({
    queryKey: ["provider-sign-in", code],
    queryFn: () => finishSignIn(code ?? "").then(() => true),
    enabled: code !== null,
    retry: false,
    refetchOnWindowFocus: false,
    refetchOnReconnect: false,
    staleTime: Number.POSITIVE_INFINITY,
  });
  useEffect(() => {
    if (!isSuccess) return;
    // What the last caller could read is not this one's. This page's own query
    // stays: made again, it would send the code a second time.
    queryClient.removeQueries({
      predicate: ({ queryKey }) => queryKey[0] !== "provider-sign-in",
    });
    navigate(next, { replace: true });
  }, [isSuccess, navigate, next, queryClient]);

  if (code && !error) return null;
  return (
    <AuthCard title="Sign in to Atom">
      <Outcome
        title="Sign in failed"
        failed
        next={{ href: "/login", label: "Back to sign in" }}
      >
        {refused ?? error?.message ?? "Nothing came back from the provider."}
      </Outcome>
    </AuthCard>
  );
}
