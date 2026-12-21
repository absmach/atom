import type { Metadata } from "next";
import { CertificateDetail } from "@/components/pki/certificate-detail";

export const metadata: Metadata = { title: "PKI Certificate" };

export default async function CertificatePage({
  params,
}: {
  params: Promise<{ credentialId: string }>;
}) {
  return <CertificateDetail credentialId={(await params).credentialId} />;
}
