import type { Metadata } from "next";
import Link from "next/link";
import { redirect } from "next/navigation";
import { SignupForm } from "@/components/auth/signup-form";
import { BrandMark } from "@/components/brand";
import { getRegistrationAvailability } from "@/lib/auth/registration";

export const metadata: Metadata = { title: "Create Account" };

export const dynamic = "force-dynamic";

export default async function RegisterPage() {
  const registration = await getRegistrationAvailability();
  if (!registration.enabled) {
    redirect("/login");
  }

  return (
    <main className="flex min-h-screen items-center justify-center wash p-4">
      <div className="w-full max-w-md rounded-xl border bg-card p-8 shadow-sm">
        <BrandMark className="mx-auto size-10" />
        <h1 className="mt-4 text-center text-xl font-semibold tracking-tight">
          Create account
        </h1>

        <div className="mt-6">
          <SignupForm
            emailVerificationRequired={registration.emailVerificationRequired}
            devAllowUnverifiedEmailLogin={
              registration.devAllowUnverifiedEmailLogin
            }
          />
        </div>

        <p className="mt-6 text-center text-sm text-muted-foreground">
          Already have access?{" "}
          <Link className="font-medium text-link hover:underline" href="/login">
            Sign in
          </Link>
        </p>
      </div>
    </main>
  );
}
