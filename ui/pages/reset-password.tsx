import { useNavigation } from "@atom/ui/navigation";
import { useState } from "react";
import * as z from "zod";
import { AuthCard } from "@/components/auth/auth-card";
import { AuthForm } from "@/components/auth/auth-form";
import { BrokenLink, Outcome } from "@/components/auth/outcome";
import { resetPassword } from "@/lib/auth/session";

const schema = z
  .object({
    password: z.string().min(1, "Password is required"),
    confirmPassword: z.string().min(1, "Confirm your password"),
  })
  .refine((values) => values.password === values.confirmPassword, {
    path: ["confirmPassword"],
    message: "Passwords do not match",
  });

/** Where the link of a password reset email leads. */
export default function ResetPasswordPage() {
  const token = useNavigation().search.get("token");
  const [done, setDone] = useState(false);
  return (
    <AuthCard title="Choose a new password">
      {done ? (
        <Outcome
          title="Password changed"
          next={{ href: "/login?reauth=1", label: "Sign in" }}
        >
          You are signed out everywhere. Sign in with the new password.
        </Outcome>
      ) : token ? (
        <AuthForm
          schema={schema}
          fields={[
            { name: "password", label: "New password", kind: "new-password" },
            {
              name: "confirmPassword",
              label: "Confirm password",
              kind: "new-password",
            },
          ]}
          submit="Change password"
          failed="Unable to change the password"
          onSubmit={async ({ password }) => {
            await resetPassword(token, password);
            setDone(true);
          }}
        />
      ) : (
        <BrokenLink
          next={{ href: "/forgot-password", label: "Ask for a new link" }}
        />
      )}
    </AuthCard>
  );
}
