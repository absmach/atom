"use client";

import { Alert, AlertDescription, AlertTitle } from "@atom/ui/alert";
import { Button } from "@atom/ui/button";
import {
  Form,
  FormControl,
  FormField,
  FormItem,
  FormLabel,
  FormMessage,
} from "@atom/ui/form";
import { Input } from "@atom/ui/input";
import { useNavigation } from "@atom/ui/navigation";
import { PasswordInput } from "@atom/ui/password-input";
import { zodResolver } from "@hookform/resolvers/zod";
import { useQueryClient } from "@tanstack/react-query";
import { Loader2 } from "lucide-react";
import { useForm } from "react-hook-form";
import * as z from "zod";
import { afterSignIn } from "@/lib/auth/after-sign-in";
import type { Prefill } from "@/lib/auth/prefill";
import { signIn } from "@/lib/auth/session";

const loginSchema = z.object({
  identifier: z.string().min(1, "Email or username is required"),
  password: z.string().min(1, "Password is required"),
});

type LoginValues = z.infer<typeof loginSchema>;

export function LoginForm({ prefill }: { prefill?: Prefill }) {
  const { search, navigate } = useNavigation();
  const queryClient = useQueryClient();

  const form = useForm<LoginValues>({
    resolver: zodResolver(loginSchema),
    defaultValues: {
      identifier: prefill?.identifier ?? "",
      password: prefill?.password ?? "",
    },
  });

  async function onSubmit(values: LoginValues) {
    try {
      await signIn(values.identifier, values.password);
    } catch (caught) {
      const message = caught instanceof Error ? caught.message : "";
      form.setError("root", { message: message || "Unable to sign in" });
      return;
    }
    // What the last caller could read is not this one's.
    queryClient.clear();
    navigate(afterSignIn(search.get("next")), { replace: true });
  }

  return (
    <Form {...form}>
      <form
        className="space-y-4 md:space-y-8"
        onSubmit={form.handleSubmit(onSubmit)}
      >
        {form.formState.errors.root ? (
          <Alert variant="destructive">
            <AlertTitle>Sign in failed</AlertTitle>
            <AlertDescription>
              {form.formState.errors.root.message}
            </AlertDescription>
          </Alert>
        ) : null}
        <FormField
          control={form.control}
          name="identifier"
          render={({ field }) => (
            <FormItem>
              <FormLabel>Email or Username</FormLabel>
              <FormControl>
                <Input autoComplete="username" {...field} />
              </FormControl>
              <FormMessage />
            </FormItem>
          )}
        />
        <FormField
          control={form.control}
          name="password"
          render={({ field }) => (
            <FormItem>
              <FormLabel>Password</FormLabel>
              <FormControl>
                <PasswordInput autoComplete="current-password" {...field} />
              </FormControl>
              <FormMessage />
            </FormItem>
          )}
        />
        <Button
          className="w-full"
          type="submit"
          disabled={form.formState.isSubmitting}
        >
          {form.formState.isSubmitting ? (
            <Loader2 className="animate-spin" />
          ) : null}
          Sign In
        </Button>
      </form>
    </Form>
  );
}
