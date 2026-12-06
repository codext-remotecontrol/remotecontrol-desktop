//! Time-based one-time codes (RFC 6238: HMAC-SHA1, 6 digits, 30 s) for the second factor of unattended access,
//! compatible with common authenticator apps.

use hmac::{Hmac, Mac};
use sha1::Sha1;

pub const SECRET_LEN: usize = 20;
const PERIOD: u64 = 30;
const DIGITS: u32 = 6;

/// A fresh random secret.
pub fn generate_secret() -> Vec<u8> {
    rand::random::<[u8; SECRET_LEN]>().to_vec()
}

/// Base32 (RFC 4648, no padding), as authenticator apps expect it.
pub fn encode_secret(secret: &[u8]) -> String {
    const ALPHABET: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
    let mut out = String::new();
    let (mut buf, mut bits) = (0u32, 0u32);
    for &b in secret {
        buf = (buf << 8) | b as u32;
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            out.push(ALPHABET[((buf >> bits) & 31) as usize] as char);
        }
    }
    if bits > 0 {
        out.push(ALPHABET[((buf << (5 - bits)) & 31) as usize] as char);
    }
    out
}

/// `otpauth://` link for a QR code. `account` is shown in the app (e.g. "Daniel's Mac (123 456 789)").
pub fn uri(secret: &[u8], account: &str) -> String {
    let label = url::form_urlencoded::byte_serialize(format!("RemoteControl:{account}").as_bytes())
        .collect::<String>()
        .replace('+', "%20");
    format!(
        "otpauth://totp/{label}?secret={}&issuer=RemoteControl&algorithm=SHA1&digits={DIGITS}&period={PERIOD}",
        encode_secret(secret)
    )
}

fn code_at(secret: &[u8], step: u64) -> u32 {
    let mut mac = Hmac::<Sha1>::new_from_slice(secret).expect("any key length");
    mac.update(&step.to_be_bytes());
    let h = mac.finalize().into_bytes();
    let off = (h[19] & 0x0f) as usize;
    let bin = u32::from_be_bytes([h[off] & 0x7f, h[off + 1], h[off + 2], h[off + 3]]);
    bin % 10u32.pow(DIGITS)
}

/// The code for a Unix time in seconds.
pub fn code(secret: &[u8], unix_secs: u64) -> String {
    format!("{:06}", code_at(secret, unix_secs / PERIOD))
}

/// Checks a code against the current step and one step either side (clock drift). Returns the matching step so
/// the caller can refuse a code that was already used.
pub fn verify(secret: &[u8], code: &str, unix_secs: u64) -> Option<u64> {
    let code: String = code.chars().filter(|c| !c.is_whitespace()).collect();
    if code.len() != DIGITS as usize || !code.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let want: u32 = code.parse().ok()?;
    let now = unix_secs / PERIOD;
    [now, now.saturating_sub(1), now + 1]
        .into_iter()
        .find(|&step| code_at(secret, step) == want)
}

pub fn unix_now() -> u64 {
    crate::api::now_ms() / 1000
}

#[cfg(test)]
mod tests {
    use super::*;

    const RFC_SECRET: &[u8] = b"12345678901234567890";

    #[test]
    fn rfc_6238_vectors() {
        // RFC 6238 appendix B (SHA-1), last six of the eight digits.
        for (t, want) in [
            (59, "287082"),
            (1111111109, "081804"),
            (1111111111, "050471"),
            (1234567890, "005924"),
            (2000000000, "279037"),
            (20000000000, "353130"),
        ] {
            assert_eq!(code(RFC_SECRET, t), want, "t = {t}");
        }
    }

    #[test]
    fn base32_and_uri() {
        assert_eq!(
            encode_secret(RFC_SECRET),
            "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ"
        );
        assert_eq!(encode_secret(b"f"), "MY");
        assert_eq!(encode_secret(b"foobar"), "MZXW6YTBOI");
        let u = uri(RFC_SECRET, "Anna's Mac (123 456 789)");
        assert!(
            u.starts_with("otpauth://totp/RemoteControl%3AAnna%27s%20Mac%20%28123%20456%20789%29?secret=GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ&issuer=RemoteControl"),
            "{u}"
        );
    }

    #[test]
    fn verify_allows_one_step_of_drift() {
        let s = generate_secret();
        assert_eq!(s.len(), SECRET_LEN);
        let t = 1_800_000_000;
        assert_eq!(verify(&s, &code(&s, t), t), Some(t / 30));
        assert_eq!(verify(&s, &code(&s, t - 30), t), Some(t / 30 - 1));
        assert_eq!(verify(&s, &code(&s, t + 30), t), Some(t / 30 + 1));
        assert_eq!(verify(&s, &code(&s, t - 90), t), None);
        let c = code(&s, t);
        assert_eq!(
            verify(&s, &format!("{} {}", &c[..3], &c[3..]), t),
            Some(t / 30)
        );
        assert_eq!(verify(&s, "12345", t), None);
        assert_eq!(verify(&s, "abcdef", t), None);
    }
}
