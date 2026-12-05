import { DurableObject } from "cloudflare:workers";

/** Per client IP and minute. docs/PROTOCOL.md "Limits". */
export const PER_MINUTE = { connect: 60, socket: 120, presence: 30 } as const;
export type LimitKind = keyof typeof PER_MINUTE;

/**
 * Exact per-IP limits over all ids: one instance per client IP (IPv6 /48), token buckets in memory. Nothing is
 * stored; an evicted instance has been idle long enough for its buckets to be full again anyway.
 */
export class Limiter extends DurableObject<Env> {
  private buckets = new Map<LimitKind, { tokens: number; at: number }>();

  take(kind: LimitKind): boolean {
    const cap = PER_MINUTE[kind];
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
