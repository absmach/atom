import { Alert, AlertDescription, AlertTitle } from "@atom/ui/alert";
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from "@atom/ui/card";
import * as React from "react";
import * as z from "zod";
import { AuthForm } from "@/components/auth/auth-form";
import { askEmailChange } from "@/lib/auth/session";

const schema = z.object({ email: z.email("Enter a valid email address") });

/** Asks for another address, which counts once the link sent to it is opened. */
export function EmailSection() {
  const [sentTo, setSentTo] = React.useState<string | null>(null);
  return (
    <Card>
      <CardHeader>
        <CardTitle>Email</CardTitle>
        <CardDescription>
          Use another address. The one you have stays until you open the link
          sent to the new one.
        </CardDescription>
      </CardHeader>
      <CardContent className="grid gap-4">
        {sentTo ? (
          <Alert>
            <AlertTitle>Check your email</AlertTitle>
            <AlertDescription>
              Unless {sentTo} belongs to another account, a link to confirm it
              is on its way.
            </AlertDescription>
          </Alert>
        ) : null}
        <AuthForm
          schema={schema}
          fields={[{ name: "email", label: "New email", kind: "email" }]}
          submit="Send me a link"
          failed="Unable to send a link"
          onSubmit={async ({ email }) => {
            setSentTo(null);
            await askEmailChange(email);
            setSentTo(email);
          }}
        />
      </CardContent>
    </Card>
  );
}
