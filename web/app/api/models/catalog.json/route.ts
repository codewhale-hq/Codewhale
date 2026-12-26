import { getEnv } from "@/lib/kv";
import { serveModelList } from "@/lib/model-list-response";

export const dynamic = "force-dynamic";

export async function GET(request: Request) {
  return (await serveModelList(request, await getEnv())) ?? new Response(null, { status: 404 });
}

export const HEAD = GET;
