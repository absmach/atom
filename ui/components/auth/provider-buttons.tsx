import { Button } from "@atom/ui/button";
import { signInWith } from "@/lib/auth/provider";

/** Sign in with an account elsewhere, then go to `next`. */
export function ProviderButtons({
  providers,
  next,
}: {
  providers: string[];
  next: string;
}) {
  if (!providers.length) return null;
  return (
    <div className="mt-4 grid gap-2">
      {providers.map((provider) => (
        <Button
          key={provider}
          variant="outline"
          onClick={() => signInWith(provider, next)}
        >
          Continue with <span className="capitalize">{provider}</span>
        </Button>
      ))}
    </div>
  );
}
