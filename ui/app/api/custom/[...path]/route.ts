import { proxyToBackend } from "@/lib/http/backend-proxy";

async function proxyCustomEndpoint(
  request: Request,
  { params }: { params: Promise<{ path: string[] }> },
) {
  const { path } = await params;
  return proxyToBackend(request, `/api/custom/${path.join("/")}`);
}

export const GET = proxyCustomEndpoint;
export const POST = proxyCustomEndpoint;
export const PUT = proxyCustomEndpoint;
export const PATCH = proxyCustomEndpoint;
export const DELETE = proxyCustomEndpoint;
