import { exports } from "cloudflare:workers";
import { expect } from "vitest";

export const BASE = "https://relay.test";
export const RELAY_HOST = "relay.test";

export type Frame = string | ArrayBuffer;

export class Client {
  private queue: Frame[] = [];
  private waiters: { resolve: (m: Frame) => void; reject: (e: Error) => void }[] = [];
  private closeInfo: { code: number; reason: string } | null = null;
  readonly closed: Promise<{ code: number; reason: string }>;

  constructor(readonly ws: WebSocket) {
    ws.binaryType = "arraybuffer";
    ws.accept();
    ws.addEventListener("message", (e) => {
      const w = this.waiters.shift();
      if (w) w.resolve(e.data as Frame);
      else this.queue.push(e.data as Frame);
    });
    this.closed = new Promise((resolve) => {
      ws.addEventListener("close", (e) => {
        this.closeInfo = { code: e.code, reason: e.reason };
        for (const w of this.waiters.splice(0)) w.reject(new Error(`closed ${e.code} ${e.reason}`));
        resolve(this.closeInfo);
      });
    });
  }

  next(timeoutMs = 5000): Promise<Frame> {
    const m = this.queue.shift();
    if (m !== undefined) return Promise.resolve(m);
    if (this.closeInfo) return Promise.reject(new Error(`closed ${this.closeInfo.code}`));
    return new Promise((resolve, reject) => {
      const w = {
        resolve: (v: Frame) => {
          clearTimeout(t);
          resolve(v);
        },
        reject: (e: Error) => {
          clearTimeout(t);
          reject(e);
        },
      };
      const t = setTimeout(() => {
        this.waiters.splice(this.waiters.indexOf(w), 1);
        reject(new Error("timeout waiting for a message"));
      }, timeoutMs);
      this.waiters.push(w);
    });
  }

  async json(timeoutMs?: number): Promise<Record<string, unknown>> {
    const m = await this.next(timeoutMs);
    expect(typeof m).toBe("string");
    return JSON.parse(m as string) as Record<string, unknown>;
  }

  async binary(timeoutMs?: number): Promise<Uint8Array> {
    const m = await this.next(timeoutMs);
    expect(m).toBeInstanceOf(ArrayBuffer);
    return new Uint8Array(m as ArrayBuffer);
  }

  send(m: string | ArrayBuffer | Uint8Array): void {
    this.ws.send(m);
  }

  close(code = 1000): void {
    this.ws.close(code, "bye");
  }

  /** Expects `{"t":"error","code":code}` followed by a close with `closeCode`. */
  async expectError(code: string, closeCode: number): Promise<void> {
    expect(await this.json()).toEqual({ t: "error", code });
    expect((await this.closed).code).toBe(closeCode);
  }
}

/** A fresh documentation-range address, so the per-IP limits of one test don't spill into another. */
export function randomIp(): string {
  const n = () => Math.floor(Math.random() * 256);
  return `10.${n()}.${n()}.${n()}`;
}

export async function open(path: string, ip = randomIp(), extra: Record<string, string> = {}): Promise<Client> {
  const res = await exports.default.fetch(BASE + path, {
    headers: { Upgrade: "websocket", "CF-Connecting-IP": ip, ...extra },
  });
  expect(res.status).toBe(101);
  return new Client(res.webSocket!);
}

export function randomId(): string {
  return String(100_000_000 + Math.floor(Math.random() * 900_000_000));
}

const b64 = (b: ArrayBuffer | Uint8Array): string => btoa(String.fromCharCode(...new Uint8Array(b)));
const b64url = (b: ArrayBuffer | Uint8Array): string =>
  b64(b).replaceAll("+", "-").replaceAll("/", "_").replace(/=+$/, "");

export class Identity {
  private constructor(
    private readonly pair: CryptoKeyPair,
    readonly publicB64: string,
  ) {}

  static async generate(): Promise<Identity> {
    const pair = (await crypto.subtle.generateKey({ name: "Ed25519" }, true, ["sign", "verify"])) as CryptoKeyPair;
    const raw = (await crypto.subtle.exportKey("raw", pair.publicKey)) as ArrayBuffer;
    return new Identity(pair, b64(raw));
  }

  async sign(msg: string): Promise<ArrayBuffer> {
    return crypto.subtle.sign("Ed25519", this.pair.privateKey, new TextEncoder().encode(msg));
  }

  async authMsg(id: string, nonce: string, relayHost = RELAY_HOST): Promise<string> {
    const sig = await this.sign(`rc-relay-auth-v1:${relayHost}:${id}:${nonce}`);
    return JSON.stringify({ t: "auth", key: this.publicB64, sig: b64(sig), name: "Test Mac", os: "macos", ver: "2.0.0" });
  }

  async acceptSig(id: string, sid: string): Promise<string> {
    return b64url(await this.sign(`rc-relay-accept-v1:${RELAY_HOST}:${id}:${sid}`));
  }
}

/** Opens a host control socket and authenticates it. */
export async function hostOnline(id: string, key: Identity, claimed?: boolean): Promise<Client> {
  const host = await open(`/v1/host?id=${id}`);
  const ch = await host.json();
  expect(ch.t).toBe("challenge");
  host.send(await key.authMsg(id, ch.nonce as string));
  const ok = await host.json();
  expect(ok.t).toBe("ok");
  if (claimed !== undefined) expect(ok.claimed).toBe(claimed);
  return host;
}

export interface Session {
  viewer: Client;
  hostSession: Client;
  sid: string;
}

/** Viewer connects, the host accepts; returns both paired session sockets. */
export async function pair(id: string, key: Identity, host: Client, ip?: string): Promise<Session> {
  const viewer = await open(`/v1/connect?id=${id}&name=Viewer&os=windows`, ip);
  const waiting = await viewer.json();
  expect(waiting.t).toBe("waiting");
  const incoming = await host.json();
  expect(incoming.t).toBe("incoming");
  expect(incoming.sid).toBe(waiting.sid);
  const sid = waiting.sid as string;
  const hostSession = await open(`/v1/accept?id=${id}&sid=${sid}&sig=${await key.acceptSig(id, sid)}`);
  expect(await hostSession.json()).toEqual({ t: "paired" });
  expect(await viewer.json()).toEqual({ t: "paired" });
  return { viewer, hostSession, sid };
}

export const b64ForTest = b64;
export const b64urlForTest = b64url;
