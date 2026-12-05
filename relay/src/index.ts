import { Close, MAX_IDS, VERSION, errorSocket, isId, rateKey } from "./util";

import type { LimitKind } from "./limiter";

export { Limiter } from "./limiter";
export { Relay } from "./relay";

const CORS = {
  "Access-Control-Allow-Origin": "*",
  "Access-Control-Allow-Methods": "GET, OPTIONS",
  "Access-Control-Allow-Headers": "*",
  "Access-Control-Max-Age": "86400",
};

function json(body: unknown, status = 200, extra: Record<string, string> = {}): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { ...CORS, "Content-Type": "application/json", "Cache-Control": "no-store", ...extra },
  });
}

async function presence(url: URL, env: Env): Promise<Response> {
  const ids = new Set<string>();
  for (const raw of (url.searchParams.get("ids") ?? "").split(",")) {
    const id = raw.trim();
    if (!id || ids.has(id)) continue;
    if (ids.size === MAX_IDS) return json({ error: "too_many_ids" }, 400);
    ids.add(id);
  }
  const entries = await Promise.all(
    [...ids].map(async (id) => {
      if (!isId(id)) return [id, { online: false, last_seen: null }] as const;
      return [id, await env.RELAY.get(env.RELAY.idFromName(id)).presence()] as const;
    }),
  );
  return json(Object.fromEntries(entries));
}

/**
 * Per-IP limit over all ids. Workers Rate Limiting is cheap but approximate per location, so it only sheds floods
 * early; the per-IP Durable Object makes the limit exact.
 */
async function allowed(env: Env, kind: LimitKind, key: string): Promise<boolean> {
  const coarse = { connect: env.CONNECT_LIMIT, socket: env.SOCKET_LIMIT, presence: env.PRESENCE_LIMIT }[kind];
  if (!(await coarse.limit({ key })).success) return false;
  return env.LIMITER.get(env.LIMITER.idFromName(`ip:${key}`)).take(kind);
}

async function handle(request: Request, env: Env): Promise<Response> {
  const url = new URL(request.url);
  if (request.method === "OPTIONS") return new Response(null, { status: 204, headers: CORS });
  if (request.method !== "GET") return new Response(null, { status: 404, headers: CORS });
  if (url.pathname === "/v1/health") return json({ ok: true, version: VERSION });

  const socket = ["/v1/host", "/v1/connect", "/v1/accept"].includes(url.pathname);
  if (!socket && url.pathname !== "/v1/presence") return new Response(null, { status: 404, headers: CORS });
  // Native clients send no Origin; refusing it keeps web pages from using their visitors' browsers.
  if (request.headers.has("Origin")) return new Response(null, { status: 403 });

  const ip = request.headers.get("CF-Connecting-IP") ?? "";
  const key = rateKey(ip);
  if (!socket) {
    if (!(await allowed(env, "presence", key))) {
      return json({ error: "rate_limited" }, 429, { "Retry-After": "60" });
    }
    return presence(url, env);
  }

  if (request.headers.get("Upgrade")?.toLowerCase() !== "websocket") {
    return new Response("expected a WebSocket upgrade", { status: 426, headers: { Upgrade: "websocket" } });
  }
  if (!(await allowed(env, url.pathname === "/v1/connect" ? "connect" : "socket", key))) {
    return errorSocket("rate_limited", Close.RATE_LIMITED);
  }
  const id = url.searchParams.get("id") ?? "";
  if (!isId(id)) return errorSocket("bad_request", Close.BAD_REQUEST);
  const headers = new Headers({
    Upgrade: "websocket",
    "x-rc-ip": ip,
    "x-rc-country": typeof request.cf?.country === "string" ? request.cf.country : "",
  });
  return env.RELAY.get(env.RELAY.idFromName(id)).fetch(new Request(url, { headers }));
}

export default {
  async fetch(request, env): Promise<Response> {
    try {
      return await handle(request, env);
    } catch (e) {
      // Invocation logs are off, so this is the only trace of a failure; no request details in it.
      console.error("relay error", e instanceof Error ? e.stack : String(e));
      return new Response(null, { status: 500 });
    }
  },
} satisfies ExportedHandler<Env>;
