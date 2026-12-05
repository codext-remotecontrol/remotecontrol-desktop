# Security

RemoteControl gives other people control of a computer, so security reports get top priority.

## Reporting a vulnerability

Please do not open a public issue. Use GitHub's private reporting
(Security -> Report a vulnerability) or write to info@codext.de (subject "Security"). You will get an answer within 3 working days.
Please include steps to reproduce, the affected version and platform.

## Design in short

- End-to-end encryption between viewer and host: X25519 key exchange, ChaCha20-Poly1305 with per-direction keys
  and replay protection. The relay only forwards encrypted bytes.
- Passwords are checked with SPAKE2 (a password-authenticated key exchange): neither the relay nor anyone on the
  network learns the password or can test guesses offline. Hosts lock out after 5 wrong passwords in 10 minutes.
- Without a password the host user must approve each session; both sides show the same 6-digit code to rule out a
  man in the middle.
- Every device has an Ed25519 identity key. The relay binds the device id to it, viewers pin it and warn when it
  changes.
- The controlled computer always shows who is connected, with a Stop button.

Details: [docs/PROTOCOL.md](docs/PROTOCOL.md).

## Supported versions

Only the latest 2.x release gets security fixes. The apps update themselves automatically.
