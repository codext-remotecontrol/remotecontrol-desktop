//! Mergeable latency histogram: logarithmic buckets 2 % wide from 0.01 ms up.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

const BASE_MS: f64 = 0.01;
const GROWTH: f64 = 1.02;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Hist {
    pub n: u64,
    pub sum: f64,
    pub max: f64,
    pub buckets: BTreeMap<u32, u64>,
}

impl Hist {
    pub fn record(&mut self, ms: f64) {
        let ms = if ms.is_finite() {
            ms.max(BASE_MS)
        } else {
            BASE_MS
        };
        let i = ((ms / BASE_MS).ln() / GROWTH.ln()).floor() as u32;
        *self.buckets.entry(i).or_default() += 1;
        self.n += 1;
        self.sum += ms;
        self.max = self.max.max(ms);
    }

    pub fn merge(&mut self, other: &Hist) {
        for (i, c) in &other.buckets {
            *self.buckets.entry(*i).or_default() += c;
        }
        self.n += other.n;
        self.sum += other.sum;
        self.max = self.max.max(other.max);
    }

    /// Upper edge of the bucket holding the `q` quantile (at most 2 % above the true value).
    pub fn quantile(&self, q: f64) -> f64 {
        if self.n == 0 {
            return 0.0;
        }
        let rank = ((self.n as f64 * q).ceil() as u64).clamp(1, self.n);
        let mut seen = 0;
        for (i, c) in &self.buckets {
            seen += c;
            if seen >= rank {
                return (BASE_MS * GROWTH.powi(*i as i32 + 1)).min(self.max);
            }
        }
        self.max
    }

    pub fn mean(&self) -> f64 {
        if self.n == 0 {
            0.0
        } else {
            self.sum / self.n as f64
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quantiles_within_two_percent() {
        let mut h = Hist::default();
        for v in 1..=1000 {
            h.record(v as f64);
        }
        for (q, want) in [(0.5, 500.0), (0.95, 950.0), (0.99, 990.0)] {
            let got = h.quantile(q);
            assert!(got >= want && got <= want * 1.021, "q{q}: {got}");
        }
        assert_eq!(h.quantile(1.0), 1000.0);
        let mut m = Hist::default();
        m.merge(&h);
        m.merge(&h);
        assert_eq!(m.n, 2000);
        assert_eq!(m.quantile(0.5), h.quantile(0.5));
        let json = serde_json::to_string(&m).unwrap();
        let back: Hist = serde_json::from_str(&json).unwrap();
        assert_eq!(back.buckets, m.buckets);
    }
}
