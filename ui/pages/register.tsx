import { Link } from "@atom/ui/navigation";
import { useQuery } from "@tanstack/react-query";
import { Navigate } from "react-router";
import { AuthCard } from "@/components/auth/auth-card";
import { SignupForm } from "@/components/auth/signup-form";
import { LoadProblem } from "@/components/load-problem";
import { registrationQuery } from "@/lib/auth/registration";

export default function RegisterPage() {
  const { data, error, refetch } = useQuery(registrationQuery);
  if (data && !data.enabled) return <Navigate to="/login" replace />;
  if (!data && !error) return null;

  return (
    <AuthCard title="Create account">
      {data ? (
        <SignupForm signInAtOnce={data.signInAtOnce} />
      ) : (
        <LoadProblem
          what="Registration"
          error={error}
          retry={() => void refetch()}
        />
      )}
      <p className="mt-6 text-center text-sm text-muted-foreground">
        Already have access?{" "}
        <Link className="font-medium text-link hover:underline" href="/login">
          Sign in
        </Link>
      </p>
    </AuthCard>
  );
}
