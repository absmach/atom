import { useParams } from "react-router";
import { AuthorityDetail } from "@/components/pki/authority-detail";

export default function AuthorityPage() {
  return <AuthorityDetail id={useParams().id ?? ""} />;
}
