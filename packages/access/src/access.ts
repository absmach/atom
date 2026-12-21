/** The answer of `POST /database/access`. */
export type Access = {
  found: boolean;
  actions: Answer[];
  fields: { name: string; read: boolean; update: boolean; ruled: boolean }[];
};

export type Answer = {
  action: string;
  allowed: boolean;
  steps: Step[];
};

export type Step = {
  kind: "guard" | "allow" | "deny";
  rule: string;
  holds: boolean;
};

/** What made the answer what it is, in a sentence. */
export function deciding({ allowed, steps }: Answer) {
  const held = (kind: Step["kind"]) =>
    steps.find((s) => s.kind === kind && s.holds)?.rule;
  if (allowed) return `Because ${held("allow") ?? "a rule allows it"}`;
  const guard = steps.find((s) => s.kind === "guard" && !s.holds);
  if (guard) return `Not true: ${guard.rule}`;
  const deny = held("deny");
  if (deny) return `Forbidden, because ${deny}`;
  return "No rule that allows it holds";
}
