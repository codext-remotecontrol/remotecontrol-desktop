import { DurableObject } from "cloudflare:workers";

/** Per client IP and minute. docs/PROTOCOL.md "Limits". */
export const PER_MINUTE = { connect: 60, socket: 120, presence: 30 } as const;
export type LimitKind = keyof typeof PER_MINUTE;

export interface LimiterEnv extends Env {
  /** Multiplies PER_MINUTE. Only the load-test environment sets it (wrangler.jsonc `env.loadtest`). */
  IP_LIMIT_FACTOR?: string;
}

/** The factor from `IP_LIMIT_FACTOR`: an integer above 1, anything else (or nothing) keeps the limits as they are. */
export function limitFactor(raw: unknown): number {
  const f = typeof raw === "string" && raw.trim() !== "" ? Number(raw) : NaN;
  return Number.isSafeInteger(f) && f > 1 ? f : 1;
}

/**
 * Exact per-IP limits over all ids: one instance per client IP (IPv6 /48), token buckets in memory. Nothing is
 * stored; an evicted instance has been idle long enough for its buckets to be full again anyway.
 */
export class Limiter extends DurableObject<LimiterEnv> {
  private buckets = new Map<LimitKind, { tokens: number; at: number }>();

  take(kind: LimitKind): boolean {
    const cap = PER_MINUTE[kind] * limitFactor(this.env.IP_LIMIT_FACTOR);
    const now = Date.now();
    const b = this.buckets.get(kind) ?? { tokens: cap, at: now };
    b.tokens = Math.min(cap, b.tokens + ((now - b.at) / 60_000) * cap);
    b.at = now;
    const ok = b.tokens >= 1;
    if (ok) b.tokens -= 1;
    this.buckets.set(kind, b);
    return ok;
  }
}
