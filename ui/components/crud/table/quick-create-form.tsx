"use client";

import { Button } from "@atom/ui/button";
import { Input } from "@atom/ui/input";
import { Label } from "@atom/ui/label";
import { Textarea } from "@atom/ui/textarea";
import * as React from "react";
import { TenantPicker } from "@/components/tenants/tenant-picker";

export function FallbackCreateForm({
  formAttributes,
  isPending,
  resourceKey,
  onSubmit,
}: {
  formAttributes?: boolean;
  isPending: boolean;
  resourceKey: string;
  onSubmit: (e: React.FormEvent<HTMLFormElement>) => void;
}) {
  return (
    <form className="grid gap-4" onSubmit={onSubmit}>
      {resourceKey !== "tenants" ? (
        <QuickField name="name" label="Name" required />
      ) : null}
      {resourceKey !== "tenants" ? <TenantPickerField /> : null}
      {formAttributes ? (
        <div className="grid gap-2">
          <Label htmlFor="attributes">Attributes JSON</Label>
          <Textarea
            id="attributes"
            name="attributes"
            placeholder='{"env":"prod"}'
          />
        </div>
      ) : null}
      <Button type="submit" disabled={isPending}>
        Save
      </Button>
    </form>
  );
}

function QuickField({
  defaultValue,
  label,
  name,
  required,
}: {
  name: string;
  label: string;
  defaultValue?: string;
  required?: boolean;
}) {
  return (
    <div className="grid gap-2">
      <RequiredLabel htmlFor={name} required={required}>
        {label}
      </RequiredLabel>
      <Input
        defaultValue={defaultValue}
        id={name}
        name={name}
        required={required}
      />
    </div>
  );
}

function RequiredLabel({
  children,
  htmlFor,
  required,
}: {
  children: React.ReactNode;
  htmlFor: string;
  required?: boolean;
}) {
  return (
    <span className="flex items-center gap-1">
      <Label htmlFor={htmlFor}>{children}</Label>
      {required ? (
        <span aria-hidden="true" className="text-destructive">
          *
        </span>
      ) : null}
    </span>
  );
}

function TenantPickerField() {
  const [value, setValue] = React.useState("");

  return (
    <div className="grid gap-2">
      <Label htmlFor="tenantId">Tenant</Label>
      <input name="tenantId" type="hidden" value={value} />
      <TenantPicker
        id="tenantId"
        onChange={setValue}
        placeholder="Select a tenant"
        value={value}
      />
    </div>
  );
}
