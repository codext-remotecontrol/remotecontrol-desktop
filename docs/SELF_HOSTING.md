# Running your own relay

The relay connects a viewer and a host when they can't reach each other directly. It only forwards encrypted
bytes: it never sees passwords, keys, screen content or input. By default the app uses `wss://rc-relay.codext.de`.
You can run your own instead, in one of three ways. All of them speak the same protocol
([PROTOCOL.md](PROTOCOL.md), section 1) and pass the same conformance tests.

Both devices of a session must use the same relay: device ids are registered per relay.

## Option 1: Cloudflare Workers

The relay in `relay/` is a Cloudflare Worker with one Durable Object per device id. It runs on the Workers Free
plan; heavy use needs the Workers Paid plan.

```sh
git clone https://github.com/codext-remotecontrol/remotecontrol-desktop.git
cd remotecontrol-desktop/relay
npm ci
npx wrangler login
```

Edit `relay/wrangler.jsonc`:

* `account_id`: your account id (`npx wrangler whoami` shows it), or delete the line to pick it interactively.
* `routes`: your hostname, e.g. `[{ "pattern": "relay.example.com", "custom_domain": true }]`. The domain must be a
  zone in the same Cloudflare account; Cloudflare creates the DNS record and certificate. Without your own domain,
  delete `routes` and set `"workers_dev": true` to get `https://rc-relay.<your-subdomain>.workers.dev`.

Then deploy and check:

```sh
npx wrangler deploy
curl https://relay.example.com/v1/health    # {"ok":true,"version":"2.0.0"}
```

`npm test` runs the test suite locally.

## Option 2: Docker

```sh
docker run -d --name rc-relay --restart unless-stopped -p 8080:8080 -v rc-relay-data:/data \
  ghcr.io/codext-remotecontrol/rc-relay:2
```

This serves plain `ws://` on port 8080 and keeps registered ids in the `rc-relay-data` volume. The app needs
`wss://`, so put a TLS reverse proxy in front. With Docker Compose and Caddy (automatic Let's Encrypt
certificates; ports 80 and 443 must reach the machine, and DNS for `relay.example.com` must point to it):

```yaml
# compose.yaml
services:
  rc-relay:
    image: ghcr.io/codext-remotecontrol/rc-relay:2
    restart: unless-stopped
    environment:
      RC_RELAY_TRUST_PROXY: "1"
    volumes:
      - rc-relay-data:/data

  caddy:
    image: caddy:2
    restart: unless-stopped
    command: caddy reverse-proxy --from relay.example.com --to rc-relay:8080
    ports:
      - "80:80"
      - "443:443"
    volumes:
      - caddy-data:/data

volumes:
  rc-relay-data:
  caddy-data:
```

```sh
docker compose up -d
curl https://relay.example.com/v1/health
```

`RC_RELAY_TRUST_PROXY=1` makes the relay rate-limit by the client address the proxy reports in `X-Forwarded-For`
(last entry) instead of the proxy's own address. Only set it when a proxy is in front.

Hosts sign their login for the relay's hostname (`relay.example.com`), and the relay checks it against the `Host`
header the proxy passes on. Caddy, nginx and Traefik keep it by default; if your proxy rewrites it, set
`RC_RELAY_PUBLIC_HOST=relay.example.com`.

To build the image yourself: `docker build -f crates/rc-relay/Dockerfile -t rc-relay .` from the repository root.

## Option 3: Plain binary

Needs Rust (https://rustup.rs).

```sh
cargo build --release -p rc-relay
./target/release/rc-relay --bind 0.0.0.0:443 --data /var/lib/rc-relay \
  --tls-cert /etc/letsencrypt/live/relay.example.com/fullchain.pem \
  --tls-key /etc/letsencrypt/live/relay.example.com/privkey.pem
```

| Option | Environment | Default |
|---|---|---|
| `--bind <addr>` | `RC_RELAY_BIND` | `0.0.0.0:8080` |
| `--data <dir>` | `RC_RELAY_DATA` | required |
| `--ephemeral` | `RC_RELAY_EPHEMERAL=1` | off. Instead of `--data`, for tests: ids live in memory and anyone can claim them again after a restart |
| `--tls-cert <file>`, `--tls-key <file>` | `RC_RELAY_TLS_CERT`, `RC_RELAY_TLS_KEY` | none: plain `ws://` |
| `--trust-proxy` | `RC_RELAY_TRUST_PROXY=1` | off |
| `--public-host <host[:port]>` | `RC_RELAY_PUBLIC_HOST` | the request's `Host` header |

Port 443 needs root or `sudo setcap cap_net_bind_service=+ep target/release/rc-relay`. Certificates are read at
start; restart the relay after renewing them. `RUST_LOG=debug` logs more detail.
The relay stores only `relay.json` in the data directory: each id with its public key and the day it was last online.
It enforces the per-IP limits of [PROTOCOL.md](PROTOCOL.md) ("Limits"), e.g. 5 new ids per IP per hour and 64 open
sockets per IP.

## Pointing the app at your relay

In the app open **Settings -> Server** and set the URL to `wss://relay.example.com` (your hostname, no path). Do this
on every device that should use it, host and viewer. The host registers its id on the new relay; if another device
already holds that id there, the host gets a new id.

Check a relay from anywhere with `curl https://relay.example.com/v1/health`, or run the conformance tests against it:

```sh
RC_RELAY_URL=wss://relay.example.com cargo test -p rc-relay --test conformance
```
