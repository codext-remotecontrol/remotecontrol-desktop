//! Device ids and one-time passwords.

use rand::Rng;

/// Alphabet of one-time passwords: lowercase letters and digits without look-alikes (0/o, 1/l/i).
const OTP_ALPHABET: &[u8] = b"abcdefghjkmnpqrstuvwxyz23456789";
pub const OTP_LEN: usize = 6;

/// A fresh random 9-digit device id (never starts with 0).
pub fn generate_id() -> String {
    rand::thread_rng()
        .gen_range(100_000_000u32..1_000_000_000)
        .to_string()
}

/// Accepts "123 456 789", "123-456-789" or "123456789" and returns the 9 digits.
pub fn normalize_id(input: &str) -> Option<String> {
    let digits: String = input
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .collect();
    let ok =
        digits.len() == 9 && digits.bytes().all(|b| b.is_ascii_digit()) && !digits.starts_with('0');
    ok.then_some(digits)
}

/// "123456789" -> "123 456 789".
pub fn format_id(id: &str) -> String {
    let mut out = String::with_capacity(11);
    for (i, c) in id.chars().enumerate() {
        if i > 0 && i % 3 == 0 {
            out.push(' ');
        }
        out.push(c);
    }
    out
}

pub fn generate_one_time_password() -> String {
    let mut rng = rand::thread_rng();
    (0..OTP_LEN)
        .map(|_| OTP_ALPHABET[rng.gen_range(0..OTP_ALPHABET.len())] as char)
        .collect()
}

/// Random session id used by the relay: 16 lowercase hex chars.
pub fn generate_sid() -> String {
    let bytes: [u8; 8] = rand::random();
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids() {
        for _ in 0..1000 {
            let id = generate_id();
            assert_eq!(normalize_id(&id).as_deref(), Some(id.as_str()));
        }
        assert_eq!(normalize_id("123 456 789").as_deref(), Some("123456789"));
        assert_eq!(normalize_id("123-456-789").as_deref(), Some("123456789"));
        assert_eq!(normalize_id("023456789"), None);
        assert_eq!(normalize_id("12345678"), None);
        assert_eq!(normalize_id("12345678a"), None);
        assert_eq!(format_id("123456789"), "123 456 789");
    }

    #[test]
    fn otp() {
        let p = generate_one_time_password();
        assert_eq!(p.len(), OTP_LEN);
        assert!(p.bytes().all(|b| OTP_ALPHABET.contains(&b)));
    }
}
