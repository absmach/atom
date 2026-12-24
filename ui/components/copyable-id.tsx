"use client";

import { Button } from "@atom/ui/button";
import { Check, Copy } from "lucide-react";
import { useState } from "react";

/** An id in full, with a button that copies it. */
export function CopyableId({ id }: { id: string }) {
  const [copied, setCopied] = useState(false);

  function copy() {
    navigator.clipboard.writeText(id).then(() => {
      setCopied(true);
      setTimeout(() => setCopied(false), 2000);
    });
  }

  return (
    <div className="flex items-center gap-2">
      <span className="break-all font-mono text-xs">{id}</span>
      <Button
        className="h-6 w-6 shrink-0"
        onClick={copy}
        size="icon"
        variant="ghost"
      >
        {copied ? (
          <Check className="size-3.5" />
        ) : (
          <Copy className="size-3.5" />
        )}
      </Button>
    </div>
  );
}
