import { useCaller } from "@/components/app-shell/console";
import { ProfileForm } from "@/components/profile/profile-form";

export default function ProfilePage() {
  return <ProfileForm entityId={useCaller().session.entityId} />;
}
