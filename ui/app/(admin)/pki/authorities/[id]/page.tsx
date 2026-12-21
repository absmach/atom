import type { Metadata } from "next";
import { AuthorityDetail } from "@/components/pki/authority-detail";

export const metadata: Metadata = { title: "PKI Authority" };

export default async function AuthorityPage({
  params,
}: {
  params: Promise<{ id: string }>;
}) {
  return <AuthorityDetail id={(await params).id} />;
}
