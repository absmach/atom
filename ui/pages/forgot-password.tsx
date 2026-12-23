import { useState } from "react";
import * as z from "zod";
import { AuthCard } from "@/components/auth/auth-card";
import { AuthForm } from "@/components/auth/auth-form";
import { Outcome } from "@/components/auth/outcome";
import { askPasswordReset } from "@/lib/auth/session";

const schema = z.object({ email: z.email("Enter a valid email address") });

export default function ForgotPasswordPage() {
  const [sentTo, setSentTo] = useState<string | null>(null);
  return (
    <AuthCard title="Forgot your password?">
      {sentTo ? (
        <Outcome
          title="Check your email"
          next={{ href: "/login", label: "Back to sign in" }}
        >
          If {sentTo} has an account here, a link to choose a new password is on
          its way.
        </Outcome>
      ) : (
        <AuthForm
          schema={schema}
          fields={[{ name: "email", label: "Email", kind: "email" }]}
          submit="Send me a link"
          failed="Unable to send a link"
          onSubmit={async ({ email }) => {
            await askPasswordReset(email);
            setSentTo(email);
          }}
        />
      )}
    </AuthCard>
  );
}
