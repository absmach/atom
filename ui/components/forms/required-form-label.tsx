import { FormLabel } from "@atom/ui/form";
import type * as React from "react";

export function RequiredFormLabel({
  children,
  required,
}: {
  children: React.ReactNode;
  required?: boolean;
}) {
  return (
    <FormLabel>
      {children}
      {required ? <span className="text-destructive"> *</span> : null}
    </FormLabel>
  );
}
