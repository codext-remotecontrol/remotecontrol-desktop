import { Close, MAX_IDS, VERSION, errorSocket, isId } from "./util";

export { Relay } from "./relay";

const CORS = {
  "Access-Control-Allow-Origin": "*",
  "Access-Control-Allow-Methods": "GET, OPTIONS",
  "Access-Control-Allow-Headers": "*",
  "Access-Control-Max-Age": "86400",
};

function json(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { ...CORS, "Content-Type": "application/json", "Cache-Control": "no-store" },
  });
}

async function presence(url: URL, env: Env): Promise<Response> {
  const ids = [...new Set((url.searchParams.get("ids") ?? "").split(",").map((s) => s.trim()).filter(Boolean))];
  if (ids.length > MAX_IDS) return json({ error: "too_many_ids" }, 400);
  const entries = await Promise.all(
    ids.map(async (id) => {
      if (!isId(id)) return [id, { online: false, last_seen: null }] as const;
      return [id, await env.RELAY.get(env.RELAY.idFromName(id)).presence()] as const;
    }),
  );
  return json(Object.fromEntries(entries));
}

export default {
  async fetch(request, env): Promise<Response> {
    const url = new URL(request.url);
    if (request.method === "OPTIONS") return new Response(null, { status: 204, headers: CORS });
    if (request.method !== "GET") return new Response(null, { status: 404, headers: CORS });

    switch (url.pathname) {
      case "/v1/health":
        return json({ ok: true, version: VERSION });
      case "/v1/presence":
        return presence(url, env);
      case "/v1/host":
      case "/v1/connect":
      case "/v1/accept": {
        if (request.headers.get("Upgrade")?.toLowerCase() !== "websocket") {
          return new Response("expected a WebSocket upgrade", { status: 426, headers: { Upgrade: "websocket" } });
        }
        const id = url.searchParams.get("id") ?? "";
        if (!isId(id)) return errorSocket("bad_request", Close.BAD_REQUEST);
        const headers = new Headers({
          Upgrade: "websocket",
          "x-rc-ip": request.headers.get("CF-Connecting-IP") ?? "",
          "x-rc-country": typeof request.cf?.country === "string" ? request.cf.country : "",
        });
        return env.RELAY.get(env.RELAY.idFromName(id)).fetch(new Request(url, { headers }));
      }
      default:
        return new Response(null, { status: 404, headers: CORS });
    }
  },
} satisfies ExportedHandler<Env>;
