import { proxyToBackend } from "@/lib/http/backend-proxy";

export function POST(request: Request) {
  return proxyToBackend(request, "/database/query");
}
