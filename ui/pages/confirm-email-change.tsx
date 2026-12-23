import { useNavigation } from "@atom/ui/navigation";
import { AuthCard } from "@/components/auth/auth-card";
import { Confirm } from "@/components/auth/confirm";
import { BrokenLink } from "@/components/auth/outcome";
import { confirmEmailChange } from "@/lib/auth/session";

const signIn = { href: "/login", label: "Go on to Atom" };

/** Where the email to a new address leads. */
export default function ConfirmEmailChangePage() {
  const token = useNavigation().search.get("token");
  return (
    <AuthCard title="Confirm your new email">
      {token ? (
        <Confirm
          question="Use the address this email came to for your account?"
          submit="Confirm email"
          act={() => confirmEmailChange(token)}
          done={{
            title: "Email changed",
            text: "Sign in with the new address from now on.",
            next: signIn,
          }}
          failed={{ title: "Unable to change the email", next: signIn }}
        />
      ) : (
        <BrokenLink next={signIn} />
      )}
    </AuthCard>
  );
}
