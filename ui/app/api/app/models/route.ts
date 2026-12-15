import { proxyToBackend } from "@/lib/http/backend-proxy";

export function GET(request: Request) {
  return proxyToBackend(request, "/app/models");
}
