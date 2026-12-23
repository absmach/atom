import { Link, useNavigation } from "@atom/ui/navigation";
import { useQuery } from "@tanstack/react-query";
import { Navigate } from "react-router";
import { AuthCard } from "@/components/auth/auth-card";
import { LoginForm } from "@/components/auth/login-form";
import { ProviderButtons } from "@/components/auth/provider-buttons";
import { afterSignIn, withNext } from "@/lib/auth/after-sign-in";
import { prefillFrom } from "@/lib/auth/prefill";
import { registrationQuery } from "@/lib/auth/registration";
import { openSession } from "@/lib/auth/session";

export default function LoginPage() {
  const { search } = useNavigation();
  const registration = useQuery(registrationQuery);
  // `reauth` is for signing in as someone else.
  const session = useQuery({
    queryKey: ["open-session"],
    queryFn: openSession,
    enabled: !search.has("reauth"),
    gcTime: 0,
    staleTime: 0,
  });
  if (session.data)
    return <Navigate to={afterSignIn(search.get("next"))} replace />;
  if (session.isLoading) return null;

  return (
    <AuthCard title="Sign in to Atom">
      <LoginForm prefill={prefillFrom(window.location)} />
      <p className="mt-4 text-center text-sm">
        <Link
          className="font-medium text-link hover:underline"
          href="/forgot-password"
        >
          Forgot your password?
        </Link>
      </p>
      <ProviderButtons
        providers={registration.data?.providers ?? []}
        next={afterSignIn(search.get("next"))}
      />
      {registration.data ? (
        <p className="mt-6 text-center text-sm text-muted-foreground">
          {registration.data.enabled ? (
            <>
              New to Atom?{" "}
              <Link
                className="font-medium text-link hover:underline"
                href={withNext("/register", search.get("next"))}
              >
                Create account
              </Link>
            </>
          ) : (
            "Need access? Ask an administrator to onboard you."
          )}
        </p>
      ) : null}
    </AuthCard>
  );
}
