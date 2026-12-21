import { useParams } from "react-router";
import { CertificateDetail } from "@/components/pki/certificate-detail";

export default function CertificatePage() {
  return <CertificateDetail credentialId={useParams().credentialId ?? ""} />;
}
