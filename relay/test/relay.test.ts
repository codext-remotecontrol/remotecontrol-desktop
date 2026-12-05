import { env, exports } from "cloudflare:workers";
import { evictDurableObject, runInDurableObject } from "cloudflare:test";
import { describe, expect, it } from "vitest";
import { Limiter, PER_MINUTE, limitFactor, type LimitKind } from "../src/limiter";
import { rateKey } from "../src/util";
import {
  BASE,
  Client,
  Identity,
  b64ForTest as b64,
  b64urlForTest as b64url,
  hostOnline,
  open,
  pair,
  randomId,
  randomIp,
} from "./helpers";

const MAX_FRAME = 256 * 1024;
const stub = (id: string) => env.RELAY.get(env.RELAY.idFromName(id));
const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

function same(a: Uint8Array, b: Uint8Array): boolean {
  if (a.length !== b.length) return false;
  for (let i = 0; i < a.length; i++) if (a[i] !== b[i]) return false;
  return true;
}

function pattern(n: number, seed: number): Uint8Array {
  const b = new Uint8Array(n);
  for (let i = 0; i < n; i++) b[i] = (i * 31 + seed * 7) & 0xff;
  if (n >= 4) new DataView(b.buffer).setUint32(0, seed);
  return b;
}

async function presence(ids: string[]): Promise<Record<string, { online: boolean; last_seen: number | null }>> {
  const res = await exports.default.fetch(`${BASE}/v1/presence?ids=${ids.join(",")}`, {
    headers: { "CF-Connecting-IP": randomIp() },
  });
  expect(res.status).toBe(200);
  expect(res.headers.get("Access-Control-Allow-Origin")).toBe("*");
  return res.json();
}

describe("http", () => {
  it("health", async () => {
    const res = await exports.default.fetch(`${BASE}/v1/health`);
    expect(res.status).toBe(200);
    expect(res.headers.get("Access-Control-Allow-Origin")).toBe("*");
    expect(await res.json()).toEqual({ ok: true, version: "2.0.0" });
  });

  it("unknown paths are 404", async () => {
    for (const p of ["/", "/v1", "/v2/health", "/v1/healthz"]) {
      const res = await exports.default.fetch(BASE + p);
      expect(res.status).toBe(404);
      await res.body?.cancel();
    }
  });

  it("cors preflight", async () => {
    const res = await exports.default.fetch(`${BASE}/v1/presence`, { method: "OPTIONS" });
    expect(res.status).toBe(204);
    expect(res.headers.get("Access-Control-Allow-Origin")).toBe("*");
  });

  it("socket paths need an upgrade", async () => {
    const res = await exports.default.fetch(`${BASE}/v1/host?id=123456789`);
    expect(res.status).toBe(426);
    await res.body?.cancel();
  });

  it("invalid id is a bad request", async () => {
    for (const p of ["/v1/host?id=012345678", "/v1/connect?id=12345", "/v1/accept?id=abc&sid=0&sig=x", "/v1/host"]) {
      await (await open(p)).expectError("bad_request", 4006);
    }
  });
});

describe("host control socket", () => {
  it("claims an id on first auth and keeps it", async () => {
    const id = randomId();
    const key = await Identity.generate();
    const a = await hostOnline(id, key, true);
    a.close();
    await a.closed;
    const b = await hostOnline(id, key, false);
    b.close();
  });

  it("refuses a different key with id_taken", async () => {
    const id = randomId();
    const owner = await Identity.generate();
    (await hostOnline(id, owner, true)).close();
    const other = await Identity.generate();
    const host = await open(`/v1/host?id=${id}`);
    const ch = await host.json();
    host.send(await other.authMsg(id, ch.nonce as string));
    await host.expectError("id_taken", 4001);
  });

  it("sends a fresh 32 byte nonce", async () => {
    const id = randomId();
    const a = await open(`/v1/host?id=${id}`);
    const b = await open(`/v1/host?id=${id}`);
    const na = (await a.json()).nonce as string;
    const nb = (await b.json()).nonce as string;
    expect(atob(na).length).toBe(32);
    expect(na).not.toBe(nb);
    a.close();
    b.close();
  });

  it("refuses bad signatures and malformed auth", async () => {
    const id = randomId();
    const key = await Identity.generate();
    const cases: ((nonce: string) => Promise<string>)[] = [
      async (nonce) => (await key.authMsg(id, nonce + "x")),
      async (nonce) => (await key.authMsg("987654321", nonce)),
      // Signed for another relay.
      async (nonce) => (await key.authMsg(id, nonce, "other-relay.example.com")),
      async () => "not json",
      async () => JSON.stringify({ t: "hello" }),
      async () => JSON.stringify({ t: "auth", key: 1, sig: 2 }),
      async (nonce) => {
        const m = JSON.parse(await key.authMsg(id, nonce)) as Record<string, string>;
        return JSON.stringify({ ...m, key: m.key!.slice(4) });
      },
      async (nonce) => {
        const m = JSON.parse(await key.authMsg(id, nonce)) as Record<string, string>;
        return JSON.stringify({ ...m, sig: "%%%" });
      },
      async (nonce) => {
        const m = JSON.parse(await key.authMsg(id, nonce)) as Record<string, string>;
        return JSON.stringify({ t: "auth", key: m.key, sig: m.sig });
      },
    ];
    for (const make of cases) {
      const host = await open(`/v1/host?id=${id}`);
      const ch = await host.json();
      host.send(await make(ch.nonce as string));
      await host.expectError("bad_auth", 4003);
    }
    // Nothing was claimed by the failed attempts.
    const host = await hostOnline(id, key, true);
    host.close();
  });

  it("refuses small-order keys that would verify any message", async () => {
    // Encodings of the 8-torsion points (curve25519-dalek EIGHT_TORSION) and a non-canonical twin.
    const keys = [
      "0100000000000000000000000000000000000000000000000000000000000000",
      "c7176a703d4dd84fba3c0b760d10670f2a2053fa2c39ccc64ec7fd7792ac037a",
      "0000000000000000000000000000000000000000000000000000000000000080",
      "26e8958fc2b227b045c3f489f2ef98f0d5dfac05d3c63339b13802886d53fc05",
      "ecffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff7f",
      "26e8958fc2b227b045c3f489f2ef98f0d5dfac05d3c63339b13802886d53fc85",
      "0000000000000000000000000000000000000000000000000000000000000000",
      "c7176a703d4dd84fba3c0b760d10670f2a2053fa2c39ccc64ec7fd7792ac03fa",
      "eeffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff7f",
    ];
    const id = randomId();
    for (const hex of keys) {
      const key = Uint8Array.from(hex.match(/../g)!, (x) => parseInt(x, 16));
      // R = identity, S = 0: valid for every message under the identity key.
      const sig = new Uint8Array(64);
      sig[0] = 1;
      const host = await open(`/v1/host?id=${id}`);
      await host.json();
      host.send(JSON.stringify({ t: "auth", key: b64(key), sig: b64(sig), name: "x", os: "linux", ver: "2" }));
      await host.expectError("bad_auth", 4003);
    }
  });

  it("closes sockets that do not authenticate in time", async () => {
    const host = await open(`/v1/host?id=${randomId()}`);
    expect((await host.json()).t).toBe("challenge");
    const t0 = Date.now();
    await host.expectError("bad_auth", 4003);
    expect(Date.now() - t0).toBeGreaterThanOrEqual(700);
  });

  it("replaces the older control socket", async () => {
    const id = randomId();
    const key = await Identity.generate();
    const a = await hostOnline(id, key, true);
    const b = await hostOnline(id, key, false);
    expect((await a.closed).code).toBe(4002);
    // The new socket is the one viewers reach.
    const viewer = await open(`/v1/connect?id=${id}&name=V&os=linux`);
    expect((await viewer.json()).t).toBe("waiting");
    expect((await b.json()).t).toBe("incoming");
    viewer.close();
    b.close();
  });

  it("answers ping with pong before and after auth", async () => {
    const id = randomId();
    const key = await Identity.generate();
    const host = await open(`/v1/host?id=${id}`);
    const ch = await host.json();
    host.send('{"t":"ping"}');
    expect(await host.json()).toEqual({ t: "pong" });
    host.send(await key.authMsg(id, ch.nonce as string));
    expect((await host.json()).t).toBe("ok");
    host.send('{"t":"ping"}');
    expect(await host.json()).toEqual({ t: "pong" });
    host.send('{ "t": "ping" }');
    expect(await host.json()).toEqual({ t: "pong" });
    host.close();
  });
});

describe("sessions", () => {
  it("viewer of an offline host gets offline", async () => {
    await (await open(`/v1/connect?id=${randomId()}&name=V&os=linux`)).expectError("offline", 4004);
    const id = randomId();
    const key = await Identity.generate();
    const host = await hostOnline(id, key, true);
    host.close();
    await host.closed;
    await sleep(50);
    await (await open(`/v1/connect?id=${id}&name=V&os=linux`)).expectError("offline", 4004);
  });

  it("tells the viewer to wait and the host who is coming", async () => {
    const id = randomId();
    const key = await Identity.generate();
    const host = await hostOnline(id, key);
    const viewer = await open(`/v1/connect?id=${id}&name=${encodeURIComponent("Anna's PC ü")}&os=windows`);
    const waiting = await viewer.json();
    expect(waiting.t).toBe("waiting");
    expect(waiting.sid).toMatch(/^[0-9a-f]{16}$/);
    expect(await host.json()).toEqual({
      t: "incoming",
      sid: waiting.sid,
      name: "Anna's PC ü",
      os: "windows",
      country: null,
    });
    viewer.close();
    host.close();
  });

  it("pairs and forwards binary frames both ways, verbatim and in order", async () => {
    const id = randomId();
    const key = await Identity.generate();
    const host = await hostOnline(id, key);
    const { viewer, hostSession } = await pair(id, key, host);
    const sizes = [1, 2, 3, 17, 1024, 65536, 131072, MAX_FRAME - 1, MAX_FRAME, 0];
    const n = 120;
    const sizeOf = (i: number) => sizes[i % sizes.length]!;
    for (let i = 0; i < n; i++) {
      viewer.send(pattern(sizeOf(i), i));
      hostSession.send(pattern(sizeOf(i + 3), i + 1000));
    }
    for (let i = 0; i < n; i++) {
      expect(same(await hostSession.binary(), pattern(sizeOf(i), i)), `viewer frame ${i}`).toBe(true);
      expect(same(await viewer.binary(), pattern(sizeOf(i + 3), i + 1000)), `host frame ${i}`).toBe(true);
    }
    // Text frames are not forwarded; ping still works on session sockets.
    viewer.send("hello");
    viewer.send('{"t":"ping"}');
    expect(await viewer.json()).toEqual({ t: "pong" });
    hostSession.send('{"t":"ping"}');
    expect(await hostSession.json()).toEqual({ t: "pong" });
    viewer.send(new Uint8Array([9]));
    expect(await hostSession.binary()).toEqual(new Uint8Array([9]));
    viewer.close();
    expect((await hostSession.closed).code).toBe(4010);
    host.close();
  });

  it("serves several sessions of one host independently", async () => {
    const id = randomId();
    const key = await Identity.generate();
    const host = await hostOnline(id, key);
    const s1 = await pair(id, key, host);
    const s2 = await pair(id, key, host);
    s1.viewer.send(new Uint8Array([1]));
    s2.viewer.send(new Uint8Array([2]));
    expect(await s1.hostSession.binary()).toEqual(new Uint8Array([1]));
    expect(await s2.hostSession.binary()).toEqual(new Uint8Array([2]));
    s1.hostSession.close();
    expect((await s1.viewer.closed).code).toBe(4010);
    s2.hostSession.send(new Uint8Array([3]));
    expect(await s2.viewer.binary()).toEqual(new Uint8Array([3]));
    s2.viewer.close();
    host.close();
  });

  it("times out when the host does not join", async () => {
    const id = randomId();
    const key = await Identity.generate();
    const host = await hostOnline(id, key);
    const viewer = await open(`/v1/connect?id=${id}&name=V&os=linux`);
    const { sid } = await viewer.json();
    expect((await host.json()).t).toBe("incoming");
    const t0 = Date.now();
    await viewer.expectError("timeout", 4005);
    expect(Date.now() - t0).toBeGreaterThanOrEqual(900);
    // The sid is dead now.
    const late = await open(`/v1/accept?id=${id}&sid=${sid}&sig=${await key.acceptSig(id, sid as string)}`);
    await late.expectError("bad_auth", 4003);
    host.close();
  });

  it("refuses bad accept signatures and unknown sids", async () => {
    const id = randomId();
    const key = await Identity.generate();
    const other = await Identity.generate();
    const host = await hostOnline(id, key);
    const viewer = await open(`/v1/connect?id=${id}&name=V&os=linux`);
    const sid = (await viewer.json()).sid as string;
    await host.json();
    const bad = [
      `/v1/accept?id=${id}&sid=${sid}&sig=${await other.acceptSig(id, sid)}`,
      `/v1/accept?id=${id}&sid=${sid}&sig=${await key.acceptSig(id, "0000000000000000")}`,
      `/v1/accept?id=${id}&sid=${sid}&sig=${b64url(new Uint8Array(64))}`,
      `/v1/accept?id=${id}&sid=${sid}&sig=`,
      `/v1/accept?id=${id}&sid=${sid}`,
      `/v1/accept?id=${id}&sid=0000000000000000&sig=${await key.acceptSig(id, "0000000000000000")}`,
      `/v1/accept?id=${id}&sid=xyz&sig=${await key.acceptSig(id, "xyz")}`,
    ];
    for (const p of bad) await (await open(p)).expectError("bad_auth", 4003);
    // The viewer is still waiting and can be accepted properly.
    const hs = await open(`/v1/accept?id=${id}&sid=${sid}&sig=${await key.acceptSig(id, sid)}`);
    expect(await hs.json()).toEqual({ t: "paired" });
    expect(await viewer.json()).toEqual({ t: "paired" });
    // A sid can be accepted only once.
    const again = await open(`/v1/accept?id=${id}&sid=${sid}&sig=${await key.acceptSig(id, sid)}`);
    await again.expectError("bad_auth", 4003);
    // Accept on an id that was never claimed.
    const nobody = randomId();
    await (await open(`/v1/accept?id=${nobody}&sid=${sid}&sig=${await key.acceptSig(nobody, sid)}`)).expectError(
      "bad_auth",
      4003,
    );
    hs.close();
    host.close();
  });

  it("closes the other side with peer_left", async () => {
    const id = randomId();
    const key = await Identity.generate();
    const host = await hostOnline(id, key);
    const a = await pair(id, key, host);
    a.hostSession.close();
    expect((await a.viewer.closed).code).toBe(4010);
    const b = await pair(id, key, host);
    b.viewer.close(1001);
    const c = await b.hostSession.closed;
    expect(c.code).toBe(4010);
    expect(c.reason).toBe("peer_left");
    // The control socket is unaffected.
    host.send('{"t":"ping"}');
    expect(await host.json()).toEqual({ t: "pong" });
    host.close();
  });

  it("refuses frames above 256 KiB with 4006", async () => {
    const id = randomId();
    const key = await Identity.generate();
    const host = await hostOnline(id, key);
    const s = await pair(id, key, host);
    s.viewer.send(new Uint8Array(MAX_FRAME));
    expect((await s.hostSession.binary()).length).toBe(MAX_FRAME);
    s.viewer.send(new Uint8Array(MAX_FRAME + 1));
    expect((await s.viewer.closed).code).toBe(4006);
    expect((await s.hostSession.closed).code).toBe(4010);
    // Also on the control socket.
    host.send(new Uint8Array(MAX_FRAME + 1));
    expect((await host.closed).code).toBe(4006);
  });

  it("rate limits connects per IP and id", async () => {
    const id = randomId();
    const key = await Identity.generate();
    const host = await hostOnline(id, key);
    // A viewer that connects and leaves again before the host accepts.
    const knock = async (ip: string) => {
      const v = await open(`/v1/connect?id=${id}&name=V&os=linux`, ip);
      expect((await v.json()).t).toBe("waiting");
      expect((await host.json()).t).toBe("incoming");
      v.close();
      await v.closed;
    };
    const limited = async (ip: string) =>
      (await open(`/v1/connect?id=${id}&name=V&os=linux`, ip)).expectError("rate_limited", 4008);
    for (let i = 0; i < 10; i++) await knock("203.0.113.1");
    await limited("203.0.113.1");
    await knock("203.0.113.2");
    // IPv6 clients count per /48.
    for (let i = 0; i < 10; i++) await knock(`2001:db8:1:${i.toString(16)}::1`);
    await limited("2001:db8:1:ffff::1");
    await knock("2001:db8:2::1");
    // The log survives eviction of the Durable Object.
    await evictDurableObject(stub(id));
    await limited("203.0.113.1");
    host.close();
  });

  it("lets at most ten viewers wait for one host", async () => {
    const id = randomId();
    const key = await Identity.generate();
    const host = await hostOnline(id, key);
    const waiting: { v: Client; sid: string }[] = [];
    for (let i = 0; i < 10; i++) {
      const v = await open(`/v1/connect?id=${id}&name=V&os=linux`);
      const sid = (await v.json()).sid as string;
      expect((await host.json()).t).toBe("incoming");
      waiting.push({ v, sid });
    }
    await (await open(`/v1/connect?id=${id}&name=V&os=linux`)).expectError("rate_limited", 4008);
    const { v, sid } = waiting.pop()!;
    const hs = await open(`/v1/accept?id=${id}&sid=${sid}&sig=${await key.acceptSig(id, sid)}`);
    expect(await hs.json()).toEqual({ t: "paired" });
    expect(await v.json()).toEqual({ t: "paired" });
    const next = await open(`/v1/connect?id=${id}&name=V&os=linux`);
    expect((await next.json()).t).toBe("waiting");
    for (const w of waiting) w.v.close();
    next.close();
    hs.close();
    host.close();
  });

  it("limits each IP over all ids", { timeout: 60_000 }, async () => {
    const ip = "203.0.113.77";
    // Token buckets refill while the test runs, so count how many get through before the first refusal.
    const until = async (attempt: () => Promise<boolean>): Promise<number> => {
      let ok = 0;
      while (await attempt()) ok++;
      return ok;
    };
    const connects = await until(async () => {
      const c = await open(`/v1/connect?id=${randomId()}&name=V&os=linux`, ip);
      const m = await c.json();
      await c.closed;
      return m.code === "offline";
    });
    expect(connects).toBeGreaterThanOrEqual(60);
    expect(connects).toBeLessThanOrEqual(63);
    const hosts: Client[] = [];
    const sockets = await until(async () => {
      const h = await open(`/v1/host?id=${randomId()}`, ip);
      hosts.push(h);
      return (await h.json()).t === "challenge";
    });
    expect(sockets).toBeGreaterThanOrEqual(120);
    expect(sockets).toBeLessThanOrEqual(126);
    await (await open(`/v1/accept?id=${randomId()}&sid=0000000000000000&sig=x`, ip)).expectError("rate_limited", 4008);
    for (const h of hosts) h.close();
    const p = (from: string) =>
      exports.default.fetch(`${BASE}/v1/presence?ids=123456789`, { headers: { "CF-Connecting-IP": from } });
    const presences = await until(async () => {
      const r = await p(ip);
      const body = (await r.json()) as Record<string, unknown>;
      if (r.status === 429) expect(body).toEqual({ error: "rate_limited" });
      return r.status === 200;
    });
    expect(presences).toBeGreaterThanOrEqual(30);
    expect(presences).toBeLessThanOrEqual(32);
    expect((await p("203.0.113.78")).status).toBe(200);
    // Other IPs, and the same IP over IPv6 in another /48, have their own budgets.
    await (await open(`/v1/connect?id=${randomId()}&name=V&os=linux`, "2001:db8:5::1")).expectError("offline", 4004);
  });

  it("refuses requests from browsers", async () => {
    const id = randomId();
    for (const path of [`/v1/host?id=${id}`, `/v1/connect?id=${id}&name=V&os=linux`, `/v1/presence?ids=${id}`]) {
      const res = await exports.default.fetch(BASE + path, {
        headers: { Upgrade: "websocket", Origin: "https://example.com", "CF-Connecting-IP": randomIp() },
      });
      expect(res.status).toBe(403);
      await res.body?.cancel();
    }
    const health = await exports.default.fetch(`${BASE}/v1/health`, { headers: { Origin: "https://example.com" } });
    expect(health.status).toBe(200);
    expect(health.headers.get("Access-Control-Allow-Origin")).toBe("*");
  });
});

describe("per-IP limit factor", () => {
  const taken = (l: Limiter, kind: LimitKind): number => {
    // Time stands still inside one synchronous run, so no tokens refill while counting.
    let n = 0;
    while (l.take(kind) && n < 1_000_000) n++;
    return n;
  };

  it("production config sets no factor and keeps the documented limits", async () => {
    expect((env as unknown as Record<string, unknown>).IP_LIMIT_FACTOR).toBeUndefined();
    expect(PER_MINUTE).toEqual({ connect: 60, socket: 120, presence: 30 });
    const stub = env.LIMITER.get(env.LIMITER.idFromName(`ip:${randomIp()}`));
    await runInDurableObject(stub, (instance: Limiter) => {
      expect(taken(instance, "connect")).toBe(60);
      expect(taken(instance, "socket")).toBe(120);
      expect(taken(instance, "presence")).toBe(30);
    });
  });

  it("only an integer above 1 relaxes the limits", async () => {
    for (const raw of [undefined, null, "", " ", "1", "0", "-5", "0.5", "1.5", "abc", "Infinity", "NaN", 1000]) {
      expect(limitFactor(raw)).toBe(1);
    }
    expect(limitFactor("1000")).toBe(1000);
    const stub = env.LIMITER.get(env.LIMITER.idFromName(`ip:${randomIp()}`));
    await runInDurableObject(stub, (_: Limiter, state: DurableObjectState) => {
      expect(taken(new Limiter(state, { ...env, IP_LIMIT_FACTOR: "3" }), "connect")).toBe(180);
      expect(taken(new Limiter(state, { ...env, IP_LIMIT_FACTOR: "0.5" }), "connect")).toBe(60);
    });
  });
});

describe("rate keys", () => {
  it("groups IPv6 by /48", () => {
    expect(rateKey("203.0.113.7")).toBe("203.0.113.7");
    expect(rateKey("2001:db8:1:2:3:4:5:6")).toBe("2001:db8:1::/48");
    expect(rateKey("2001:0db8:0001:ffff::9")).toBe("2001:db8:1::/48");
    expect(rateKey("2001:db8::1")).toBe("2001:db8:0::/48");
    expect(rateKey("::ffff:203.0.113.7")).toBe("203.0.113.7");
    expect(rateKey("::1")).toBe("0:0:0::/48");
  });
});

describe("presence", () => {
  it("reports online, last_seen and unknown ids", async () => {
    const id = randomId();
    const unknown = randomId();
    const key = await Identity.generate();
    const t0 = Date.now();
    const host = await hostOnline(id, key);
    let p = await presence([id, unknown, "bogus"]);
    expect(p[id]!.online).toBe(true);
    // last_seen is the start of the UTC day.
    expect(p[id]!.last_seen).toBe(t0 - (t0 % 86_400_000));
    expect(p[unknown]).toEqual({ online: false, last_seen: null });
    expect(p.bogus).toEqual({ online: false, last_seen: null });
    host.close();
    await host.closed;
    await sleep(50);
    p = await presence([id]);
    expect(p[id]!.online).toBe(false);
    expect(p[id]!.last_seen).toBe(t0 - (t0 % 86_400_000));
  });

  it("accepts at most 100 ids", async () => {
    const ids = Array.from({ length: 100 }, (_, i) => String(100_000_000 + i));
    expect(Object.keys(await presence(ids)).length).toBe(100);
    const res = await exports.default.fetch(`${BASE}/v1/presence?ids=${[...ids, "999999999"].join(",")}`);
    expect(res.status).toBe(400);
    await res.body?.cancel();
    expect(await presence([])).toEqual({});
  });
});

describe("hibernation", () => {
  it("keeps the host online and sessions working across eviction", async () => {
    const id = randomId();
    const key = await Identity.generate();
    const host = await hostOnline(id, key);
    const s = await pair(id, key, host);
    s.viewer.send(new Uint8Array([1]));
    expect(await s.hostSession.binary()).toEqual(new Uint8Array([1]));

    await evictDurableObject(stub(id));

    expect((await presence([id]))[id]!.online).toBe(true);
    s.viewer.send(new Uint8Array([2]));
    s.hostSession.send(new Uint8Array([3]));
    expect(await s.hostSession.binary()).toEqual(new Uint8Array([2]));
    expect(await s.viewer.binary()).toEqual(new Uint8Array([3]));

    // A new viewer while the DO was evicted: waiting, pairing and timeouts still work.
    await evictDurableObject(stub(id));
    const s2 = await pair(id, key, host);
    s2.hostSession.send(new Uint8Array([4]));
    expect(await s2.viewer.binary()).toEqual(new Uint8Array([4]));

    const v3 = await open(`/v1/connect?id=${id}&name=V&os=linux`);
    expect((await v3.json()).t).toBe("waiting");
    expect((await host.json()).t).toBe("incoming");
    await evictDurableObject(stub(id));
    await v3.expectError("timeout", 4005);

    await evictDurableObject(stub(id));
    s.viewer.close();
    expect((await s.hostSession.closed).code).toBe(4010);
    await evictDurableObject(stub(id));
    const b = await hostOnline(id, key, false);
    expect((await host.closed).code).toBe(4002);
    s2.viewer.close();
    b.close();
  });

  it("times out unauthenticated sockets across eviction", async () => {
    const id = randomId();
    const host = await open(`/v1/host?id=${id}`);
    await host.json();
    await evictDurableObject(stub(id));
    await host.expectError("bad_auth", 4003);
  });
});
