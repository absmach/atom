import { redirect } from "next/navigation";
import { AppShell } from "@/components/app-shell/app-shell";
import { ATOM_UI_DENIED_PATH } from "@/lib/auth/constants";
import {
  getAtomUiSession,
  getServerSession,
  isExpired,
} from "@/lib/auth/session";
import { getEntityProfile } from "@/lib/entity/profile";

export const dynamic = "force-dynamic";
const REAUTH_PATH = "/login?reauth=1";

export default async function AdminLayout({
  children,
}: {
  children: React.ReactNode;
}) {
  const session = await getServerSession();
  if (!session || isExpired(session.expiresAt)) {
    redirect(REAUTH_PATH);
  }
  const access = await getAtomUiSession();
  if (access.status === 403) redirect(ATOM_UI_DENIED_PATH);
  if (access.status !== 200) redirect(REAUTH_PATH);

  let profile: Awaited<ReturnType<typeof getEntityProfile>>;
  try {
    profile = await getEntityProfile(session.entityId);
  } catch {
    redirect(REAUTH_PATH);
  }
  if (!profile) {
    redirect(REAUTH_PATH);
  }

  return (
    <AppShell
      entityName={profile.name}
      entityKind={profile.kind}
      sessionExpiresAt={session.expiresAt}
    >
      {children}
    </AppShell>
  );
}
