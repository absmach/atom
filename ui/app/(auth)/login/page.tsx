import type { Metadata } from "next";
import Link from "next/link";
import { LoginForm } from "@/components/auth/login-form";
import { BrandMark } from "@/components/brand";
import { getDevLogin } from "@/lib/auth/dev-login";
import { getRegistrationAvailability } from "@/lib/auth/registration";

export const metadata: Metadata = { title: "Sign In" };

export const dynamic = "force-dynamic";

export default async function LoginPage({
  searchParams,
}: {
  searchParams: Promise<{ as?: string | string[] }>;
}) {
  const devLogin = getDevLogin((await searchParams).as);
  const registration = await getRegistrationAvailability();

  return (
    <main className="flex min-h-screen items-center justify-center wash p-4">
      <div className="w-full max-w-md rounded-xl border bg-card p-8 shadow-sm">
        <BrandMark className="mx-auto size-10" />
        <h1 className="mt-4 text-center text-xl font-semibold tracking-tight">
          Sign in to Atom
        </h1>

        <div className="mt-6">
          <LoginForm devLogin={devLogin} />
        </div>
        {registration.uiRegistrationEnabled && registration.configLoaded ? (
          <RegistrationPrompt enabled={registration.selfRegistrationEnabled} />
        ) : null}
      </div>
    </main>
  );
}

function RegistrationPrompt({ enabled }: { enabled: boolean }) {
  if (!enabled) {
    return (
      <p className="mt-6 text-center text-sm text-muted-foreground">
        Need access? Ask an administrator to onboard you.
      </p>
    );
  }

  return (
    <p className="mt-6 text-center text-sm text-muted-foreground">
      New to Atom?{" "}
      <Link className="font-medium text-link hover:underline" href="/register">
        Create account
      </Link>
    </p>
  );
}
