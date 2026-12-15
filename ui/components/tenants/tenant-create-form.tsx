"use client";

import { zodResolver } from "@hookform/resolvers/zod";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { type UseFormReturn, useForm } from "react-hook-form";
import { toast } from "sonner";
import { z } from "zod";
import { RequiredFormLabel } from "@/components/forms/required-form-label";
import { Button } from "@/components/ui/button";
import {
  Form,
  FormControl,
  FormField,
  FormItem,
  FormMessage,
} from "@/components/ui/form";
import { Input } from "@/components/ui/input";
import { graphqlClient } from "@/lib/graphql/client";

const CREATE_TENANT_MUTATION = `
  mutation CreateTenant($input: CreateTenantInput!) {
    createTenant(input: $input) {
      id
      name
      alias
      status
      createdAt
      updatedAt
    }
  }
`;

const UPDATE_TENANT_MUTATION = `
  mutation UpdateTenant($id: ID!, $input: UpdateTenantInput!) {
    updateTenant(id: $id, input: $input) {
      id
      name
      alias
      status
      createdAt
      updatedAt
    }
  }
`;

const tenantFormSchema = z.object({
  name: z.string().trim().min(1, "Name is required."),
  alias: z.string().trim(),
});

type TenantFormValues = z.infer<typeof tenantFormSchema>;
export type TenantFormInitialValues = {
  id: string;
  name?: string | null;
  alias?: string | null;
};

const defaultValues: TenantFormValues = {
  name: "",
  alias: "",
};

export function TenantCreateForm({
  tenant,
  onCancel,
  onCreated,
}: {
  tenant?: TenantFormInitialValues;
  onCancel: () => void;
  onCreated: () => void;
}) {
  const mode = tenant ? "edit" : "create";
  const initialValues = tenantFormValuesFromTenant(tenant);
  const form = useForm<TenantFormValues>({
    resolver: zodResolver(tenantFormSchema),
    defaultValues: initialValues,
  });

  const queryClient = useQueryClient();

  const createTenant = useMutation({
    mutationFn: async (values: TenantFormValues) =>
      graphqlClient({
        query: CREATE_TENANT_MUTATION,
        variables: {
          input: removeEmptyValues({
            name: values.name,
            alias: values.alias,
          }),
        },
      }),
    onSuccess: () => {
      toast.success("Tenant created");
      form.reset(defaultValues);
      queryClient.invalidateQueries({ queryKey: ["tenant-switcher"] });
      onCreated();
    },
    onError: (error) => toast.error(error.message),
  });
  const updateTenant = useMutation({
    mutationFn: async (values: TenantFormValues) => {
      if (!tenant) throw new Error("Tenant is required for update.");
      return graphqlClient({
        query: UPDATE_TENANT_MUTATION,
        variables: {
          id: tenant.id,
          input: {
            name: values.name,
            alias: values.alias || null,
          },
        },
      });
    },
    onSuccess: () => {
      toast.success("Tenant updated");
      queryClient.invalidateQueries({ queryKey: ["tenant-switcher"] });
      onCreated();
    },
    onError: (error) => toast.error(error.message),
  });

  function submit(values: TenantFormValues) {
    if (mode === "edit") {
      updateTenant.mutate(values);
      return;
    }
    createTenant.mutate(values);
  }

  return (
    <Form {...form}>
      <form className="grid gap-4" onSubmit={form.handleSubmit(submit)}>
        <TextField form={form} label="Name" name="name" required />
        <TextField form={form} label="Alias" name="alias" />
        <div className="flex justify-end gap-2">
          <Button onClick={onCancel} type="button" variant="outline">
            Cancel
          </Button>
          <Button
            type="submit"
            disabled={createTenant.isPending || updateTenant.isPending}
          >
            {mode === "edit" ? "Update tenant" : "Save tenant"}
          </Button>
        </div>
      </form>
    </Form>
  );
}

function tenantFormValuesFromTenant(
  tenant: TenantFormInitialValues | undefined,
): TenantFormValues {
  if (!tenant) return defaultValues;
  return {
    name: tenant.name ?? "",
    alias: tenant.alias ?? "",
  };
}

function TextField({
  form,
  label,
  name,
  required,
}: {
  form: UseFormReturn<TenantFormValues>;
  label: string;
  name: "name" | "alias";
  required?: boolean;
}) {
  return (
    <FormField
      control={form.control}
      name={name}
      render={({ field }) => (
        <FormItem>
          <RequiredFormLabel required={required}>{label}</RequiredFormLabel>
          <FormControl>
            <Input {...field} />
          </FormControl>
          <FormMessage />
        </FormItem>
      )}
    />
  );
}

function removeEmptyValues(values: Record<string, unknown>) {
  return Object.fromEntries(
    Object.entries(values).filter(([, value]) => {
      if (value === undefined || value === null || value === "") return false;
      if (Array.isArray(value) && value.length === 0) return false;
      return true;
    }),
  );
}
