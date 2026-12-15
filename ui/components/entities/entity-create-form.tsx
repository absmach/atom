"use client";

import { zodResolver } from "@hookform/resolvers/zod";
import { useMutation, useQuery } from "@tanstack/react-query";
import * as React from "react";
import { type UseFormReturn, useForm } from "react-hook-form";
import { toast } from "sonner";
import { z } from "zod";
import { useTenant } from "@/components/app-shell/tenant-provider";
import { RequiredFormLabel } from "@/components/forms/required-form-label";
import { Button } from "@/components/ui/button";
import {
  Form,
  FormControl,
  FormField,
  FormItem,
  FormLabel,
  FormMessage,
} from "@/components/ui/form";
import { Input } from "@/components/ui/input";
import { JsonEditor } from "@/components/ui/json-editor";
import { Label } from "@/components/ui/label";
import {
  Select,
  SelectContent,
  SelectGroup,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { graphqlClient } from "@/lib/graphql/client";
import { GLOBAL_TENANT } from "@/lib/tenant/context";

const TENANTS_QUERY = `
  query EntityFormTenants {
    tenants(limit: 100, offset: 0) {
      items { id name }
    }
  }
`;

const CREATE_ENTITY_MUTATION = `
  mutation CreateEntity($input: CreateEntityInput!) {
    createEntity(input: $input) {
      id
      kind
      name
      alias
      externalId
      tenantId
      status
      createdAt
      updatedAt
    }
  }
`;

const UPDATE_ENTITY_MUTATION = `
  mutation UpdateEntity($id: ID!, $input: UpdateEntityInput!) {
    updateEntity(id: $id, input: $input) {
      id
      kind
      name
      alias
      externalId
      tenantId
      status
      updatedAt
    }
  }
`;

const ENTITY_KINDS = [
  "human",
  "device",
  "service",
  "workload",
  "application",
] as const;
const GLOBAL_TENANT_VALUE = "__global__";

type TenantOption = { id: string; name: string };
type TenantsData = { tenants: { items: TenantOption[] } };
const entityFormSchema = z.object({
  name: z.string().trim().min(1, "Name is required."),
  alias: z.string().trim(),
  externalId: z.string().trim(),
  kind: z.enum(ENTITY_KINDS),
  tenantId: z.string().trim(),
  attributes: z.string().trim(),
});

const entityFormResolverSchema = entityFormSchema.superRefine((values, ctx) => {
  try {
    parseAttributesJson(values.attributes);
  } catch (error) {
    ctx.addIssue({
      code: "custom",
      path: ["attributes"],
      message:
        error instanceof Error
          ? error.message
          : "Attributes must be valid JSON.",
    });
  }
});

type EntityFormValues = z.infer<typeof entityFormSchema>;

export type EntityFormInitialValues = {
  id: string;
  name: string;
  alias: string;
  externalId: string;
  kind: (typeof ENTITY_KINDS)[number];
  tenantId: string;
  attributes: Record<string, unknown>;
};

const defaultValues: EntityFormValues = {
  name: "",
  alias: "",
  externalId: "",
  kind: "human",
  tenantId: "",
  attributes: "{}",
};

export function EntityCreateForm({
  entity,
  onCancel,
  onCreated,
}: {
  entity?: EntityFormInitialValues;
  onCancel: () => void;
  onCreated: () => void;
}) {
  const form = useForm<EntityFormValues>({
    resolver: zodResolver(entityFormResolverSchema),
    defaultValues: entity
      ? {
          name: entity.name,
          alias: entity.alias,
          externalId: entity.externalId,
          kind: entity.kind,
          tenantId: entity.tenantId,
          attributes: Object.keys(entity.attributes).length
            ? JSON.stringify(entity.attributes, null, 2)
            : "{}",
        }
      : defaultValues,
  });
  const saveEntity = useMutation({
    mutationFn: async (values: EntityFormValues) => {
      const attributes = parseAttributesJson(values.attributes);
      if (entity) {
        await graphqlClient({
          query: UPDATE_ENTITY_MUTATION,
          variables: {
            id: entity.id,
            input: {
              ...removeEmptyValues({
                name: values.name,
                kind: values.kind,
                tenantId: values.tenantId,
                attributes,
              }),
              alias: values.alias || null,
              externalId: values.externalId || null,
            },
          },
        });
      } else {
        await graphqlClient({
          query: CREATE_ENTITY_MUTATION,
          variables: {
            input: removeEmptyValues({
              name: values.name,
              alias: values.alias,
              externalId: values.externalId,
              kind: values.kind,
              tenantId: values.tenantId,
              attributes,
            }),
          },
        });
      }
    },
    onSuccess: () => {
      toast.success(entity ? "Entity updated" : "Entity created");
      if (!entity) form.reset(defaultValues);
      onCreated();
    },
    onError: (error) => toast.error(error.message),
  });

  function submit(values: EntityFormValues) {
    saveEntity.mutate(values);
  }

  return (
    <Form {...form}>
      <form className="grid gap-4" onSubmit={form.handleSubmit(submit)}>
        <TextField form={form} label="Name" name="name" required />
        <TextField form={form} label="Alias" name="alias" />
        <TextField form={form} label="External ID" name="externalId" />
        <KindSelectField form={form} />
        <TenantSelectField form={form} />
        <JsonAttributesField form={form} />
        <div className="flex justify-end gap-2">
          <Button onClick={onCancel} type="button" variant="outline">
            Cancel
          </Button>
          <Button type="submit" disabled={saveEntity.isPending}>
            {entity ? "Save changes" : "Save entity"}
          </Button>
        </div>
      </form>
    </Form>
  );
}

function TextField({
  form,
  label,
  name,
  required,
}: {
  form: UseFormReturn<EntityFormValues>;
  label: string;
  name: "name" | "alias" | "externalId";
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

function KindSelectField({ form }: { form: UseFormReturn<EntityFormValues> }) {
  return (
    <FormField
      control={form.control}
      name="kind"
      render={({ field }) => (
        <FormItem>
          <RequiredFormLabel required>Kind</RequiredFormLabel>
          <Select onValueChange={field.onChange} value={field.value}>
            <FormControl>
              <SelectTrigger className="w-full">
                <SelectValue />
              </SelectTrigger>
            </FormControl>
            <SelectContent>
              <SelectGroup>
                {ENTITY_KINDS.map((kind) => (
                  <SelectItem key={kind} value={kind}>
                    {kind}
                  </SelectItem>
                ))}
              </SelectGroup>
            </SelectContent>
          </Select>
          <FormMessage />
        </FormItem>
      )}
    />
  );
}

function TenantSelectField({
  form,
}: {
  form: UseFormReturn<EntityFormValues>;
}) {
  const { selection } = useTenant();
  const isTenantScoped = selection.id !== "" && selection.id !== GLOBAL_TENANT;

  const { data } = useQuery({
    queryKey: ["entity-create-tenants"],
    queryFn: ({ signal }) =>
      graphqlClient<TenantsData>({ query: TENANTS_QUERY, signal }),
    staleTime: 60_000,
    enabled: !isTenantScoped,
  });
  const tenants = data?.tenants.items ?? [];

  React.useEffect(() => {
    if (isTenantScoped) form.setValue("tenantId", selection.id);
  }, [isTenantScoped, selection.id, form]);

  if (isTenantScoped) {
    return (
      <div className="grid gap-2">
        <Label>Tenant</Label>
        <div className="text-sm text-muted-foreground">{selection.name}</div>
      </div>
    );
  }

  return (
    <FormField
      control={form.control}
      name="tenantId"
      render={({ field }) => (
        <FormItem>
          <FormLabel>Tenant</FormLabel>
          <Select
            onValueChange={(value) =>
              field.onChange(value === GLOBAL_TENANT_VALUE ? "" : value)
            }
            value={field.value || GLOBAL_TENANT_VALUE}
          >
            <FormControl>
              <SelectTrigger className="w-full">
                <SelectValue />
              </SelectTrigger>
            </FormControl>
            <SelectContent>
              <SelectGroup>
                <SelectItem value={GLOBAL_TENANT_VALUE}>Global</SelectItem>
                {tenants.map((tenant) => (
                  <SelectItem key={tenant.id} value={tenant.id}>
                    {tenant.name}
                  </SelectItem>
                ))}
              </SelectGroup>
            </SelectContent>
          </Select>
          <FormMessage />
        </FormItem>
      )}
    />
  );
}

function JsonAttributesField({
  form,
}: {
  form: UseFormReturn<EntityFormValues>;
}) {
  return (
    <FormField
      control={form.control}
      name="attributes"
      render={({ field }) => (
        <FormItem className="min-w-0">
          <FormLabel>Attributes JSON</FormLabel>
          <FormControl>
            <JsonEditor
              value={field.value}
              onChange={field.onChange}
              className="[&_.cm-editor]:min-h-48"
            />
          </FormControl>
          <FormMessage />
        </FormItem>
      )}
    />
  );
}

function parseAttributesJson(value: string) {
  if (!value.trim()) return {};
  const parsed = JSON.parse(value);
  if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) {
    throw new Error("Attributes JSON must be a JSON object.");
  }
  return parsed as Record<string, unknown>;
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
