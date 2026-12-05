/** Collects durations and hands out their median and 95th percentile. */
export class Samples {
  private values: number[] = []

  add(ms: number) {
    this.values.push(ms)
  }

  get size() {
    return this.values.length
  }

  /** Percentiles of everything added since the last call, or null when nothing was added. */
  take(): { p50: number; p95: number; n: number } | null {
    const v = this.values.sort((a, b) => a - b)
    this.values = []
    if (!v.length) return null
    const at = (q: number) => v[Math.min(v.length - 1, Math.floor(q * v.length))]
    return { p50: at(0.5), p95: at(0.95), n: v.length }
  }
}
