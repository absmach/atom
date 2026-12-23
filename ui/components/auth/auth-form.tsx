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
import { PasswordInput } from "@atom/ui/password-input";
import { zodResolver } from "@hookform/resolvers/zod";
import { Loader2 } from "lucide-react";
import { type DefaultValues, type Path, useForm } from "react-hook-form";
import type * as z from "zod";

type Values = Record<string, string>;

/** A form of an `AuthCard`: text fields, and why Atom refused them. */
export function AuthForm<T extends Values>({
  schema,
  fields,
  submit,
  failed,
  onSubmit,
}: {
  schema: z.ZodType<T, T>;
  fields: {
    name: Path<T>;
    label: string;
    kind: "email" | "new-password";
  }[];
  submit: string;
  failed: string;
  onSubmit: (values: T) => Promise<void>;
}) {
  const form = useForm<T, unknown, T>({
    resolver: zodResolver(schema),
    defaultValues: Object.fromEntries(
      fields.map(({ name }) => [name, ""]),
    ) as DefaultValues<T>,
  });
  const { errors, isSubmitting } = form.formState;

  return (
    <Form {...form}>
      <form
        className="space-y-4 md:space-y-6"
        onSubmit={form.handleSubmit((values) =>
          onSubmit(values).catch((caught) =>
            form.setError("root", {
              message: caught instanceof Error ? caught.message : failed,
            }),
          ),
        )}
      >
        {errors.root ? (
          <Alert variant="destructive">
            <AlertTitle>{failed}</AlertTitle>
            <AlertDescription>{errors.root.message}</AlertDescription>
          </Alert>
        ) : null}
        {fields.map(({ name, label, kind }) => (
          <FormField
            key={name}
            control={form.control}
            name={name}
            render={({ field }) => (
              <FormItem>
                <FormLabel>{label}</FormLabel>
                <FormControl>
                  {kind === "email" ? (
                    <Input autoComplete="email" type="email" {...field} />
                  ) : (
                    <PasswordInput autoComplete={kind} {...field} />
                  )}
                </FormControl>
                <FormMessage />
              </FormItem>
            )}
          />
        ))}
        <Button className="w-full" type="submit" disabled={isSubmitting}>
          {isSubmitting ? <Loader2 className="animate-spin" /> : null}
          {submit}
        </Button>
      </form>
    </Form>
  );
}
