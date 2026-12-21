import type { Metadata } from "next";
import { ApiEndpointsWorkspace } from "@/components/endpoints/api-endpoints-workspace";

export const metadata: Metadata = { title: "Endpoints" };

export default function EndpointsPage() {
  return <ApiEndpointsWorkspace />;
}
