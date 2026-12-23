import { Link, useNavigation } from "@atom/ui/navigation";
import { useQuery } from "@tanstack/react-query";
import { Navigate } from "react-router";
import { AuthCard } from "@/components/auth/auth-card";
import { SignupForm } from "@/components/auth/signup-form";
import { LoadProblem } from "@/components/load-problem";
import { withNext } from "@/lib/auth/after-sign-in";
import { registrationQuery } from "@/lib/auth/registration";

export default function RegisterPage() {
  const { data, error, refetch } = useQuery(registrationQuery);
  const signIn = withNext("/login", useNavigation().search.get("next"));
  if (data && !data.enabled) return <Navigate to={signIn} replace />;
  if (!data && !error) return null;

  return (
    <AuthCard title="Create account">
      {data ? (
        <SignupForm signInAtOnce={data.signInAtOnce} signIn={signIn} />
      ) : (
        <LoadProblem
          what="Registration"
          error={error}
          retry={() => void refetch()}
        />
      )}
      <p className="mt-6 text-center text-sm text-muted-foreground">
        Already have access?{" "}
        <Link className="font-medium text-link hover:underline" href={signIn}>
          Sign in
        </Link>
      </p>
    </AuthCard>
  );
}
