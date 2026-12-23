//! Setting up the authenticator app for the second factor of unattended access.

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use qrcode::QrCode;
use qrcode::render::svg;
use rc_engine::totp;

use crate::backend::{BackendError, BackendResult};
use crate::types::SecondFactorSetup;

/// A QR code as an SVG document.
pub fn qr_svg(text: &str) -> BackendResult<String> {
    Ok(QrCode::new(text.as_bytes())
        .map_err(|e| BackendError::internal(format!("QR code: {e}")))?
        .render::<svg::Color>()
        .min_dimensions(220, 220)
        .quiet_zone(true)
        .build())
}

/// A new secret and how to show it. `account` labels the entry in the app.
pub fn setup(account: &str) -> BackendResult<(Vec<u8>, SecondFactorSetup)> {
    let secret = totp::generate_secret();
    let uri = totp::uri(&secret, account);
    let qr_svg = qr_svg(&uri)?;
    let base32 = totp::encode_secret(&secret);
    let grouped = base32
        .as_bytes()
        .chunks(4)
        .map(|c| String::from_utf8_lossy(c).into_owned())
        .collect::<Vec<_>>()
        .join(" ");
    Ok((
        secret,
        SecondFactorSetup {
            secret: grouped,
            uri,
            qr_svg,
        },
    ))
}

/// Checks the first code from the app against the secret being set up.
pub fn confirm(pending: Option<&[u8]>, code: &str) -> BackendResult<()> {
    let secret = pending.ok_or_else(|| BackendError::not_found("Start the setup again"))?;
    match totp::verify(secret, code, totp::unix_now()) {
        Some(_) => Ok(()),
        None => Err(BackendError::invalid_argument(
            "This code is not right. Check the time on both devices and try the current code.",
        )),
    }
}

pub fn encode(secret: &[u8]) -> String {
    B64.encode(secret)
}

pub fn decode(stored: &str) -> Option<Vec<u8>> {
    B64.decode(stored.trim()).ok().filter(|s| s.len() >= 10)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn setup_and_confirm() {
        let (secret, shown) = setup("Anna's Mac (123 456 789)").unwrap();
        assert!(shown.uri.starts_with("otpauth://totp/RemoteControl%3A"));
        assert!(shown.qr_svg.starts_with("<?xml") && shown.qr_svg.contains("<svg"));
        assert_eq!(shown.secret.replace(' ', ""), totp::encode_secret(&secret));
        let code = totp::code(&secret, totp::unix_now());
        assert!(confirm(Some(&secret), &code).is_ok());
        assert!(confirm(Some(&secret), "12345").is_err());
        assert!(confirm(None, &code).is_err());
        assert_eq!(decode(&encode(&secret)), Some(secret));
        assert_eq!(decode("not base64!"), None);
    }
}
