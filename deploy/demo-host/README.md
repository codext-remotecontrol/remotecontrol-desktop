# Demo computer

A small Linux desktop that shares its screen with `rc-cli host`, 24/7, for app store reviewers, end-to-end tests and
store screenshots. Debian, Xvfb 1920x1200, XFCE parts, a few offline apps. It only makes outgoing connections.

**Run**, from the repository root: `RC_PASSWORD=... docker compose --project-directory . -f deploy/demo-host/docker-compose.yml up -d --build`.
In Coolify it is a Docker Compose resource: base directory `/`, compose file `/deploy/demo-host/docker-compose.yml`, one
runtime variable `RC_PASSWORD`. A push deploys nothing; press Redeploy there.

**Id**: made on the first start and kept with its key in the volume `identity`. Delete the volume and the id changes.
Read it with `docker exec <container> cat /data/identity.json` (this also shows the key).

**Lockdown**: three users in one container, read-only except for tmpfs.

* `demo` runs the desktop: no network at all (nftables, loopback included), no capabilities, no setuid programs,
  nothing executable in its home folder, limits on processes and memory.
* `rc` runs `rc-cli`: DNS and HTTPS to public IPv4 addresses only. `x` runs the X server.
* The password and key are readable by root only; `rc-cli` gets them at its start.
* `test-lockdown.sh` checks this from the inside: send it to the demo computer and run it in the terminal there.

**Reset**: 30 minutes after the last session, 3 hours after the first one (also during a session) and at 03:00 UTC (not
during a session) every process ends, the home folder is made new from `home/` and the desktop starts again; also when
the X server, desktop or `rc-cli` ends, or the relay hasn't seen the computer for 5 minutes. The container is healthy
while the relay says the id is online.
