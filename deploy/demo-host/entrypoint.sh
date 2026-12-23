#!/bin/bash
# Runs the demo computer. Three users share the work, so the desktop's user can reach neither the network nor the
# password and key:
#   x     the X server
#   demo  the desktop and its apps: no network, no capabilities
#   rc    rc-cli: DNS and HTTPS only
# "Reset" means: end everything, empty the home folder, start again.
set -euo pipefail

SECRETS=/run/secrets-demo # root only
STATE=/run/state          # root only; online: touched while the relay sees this computer
IDENTITY=/data/identity.json

if [[ ${1:-} != supervise ]]; then
  : "${RC_PASSWORD:?set RC_PASSWORD}"
  nft -f /etc/demo/firewall.nft
  install -d -m 700 "$SECRETS" "$STATE" /data
  (umask 077 && printf %s "$RC_PASSWORD" >"$SECRETS/password")
  # From here on without the environment (password) and without the right to change the firewall.
  exec env -i PATH="$PATH" setpriv --no-new-privs --inh-caps=-net_admin --bounding-set=-net_admin "$0" supervise
fi

log() { echo "$(date -u +%FT%TZ) $*"; }

# as <user> <command...>: no capabilities, clean environment
as() {
  local user=$1 && shift
  setpriv --reuid="$user" --regid="$user" --init-groups --bounding-set=-all --inh-caps=-all \
    env -i PATH=/usr/local/bin:/usr/bin:/bin HOME=/home/demo USER="$user" LANG=en_US.UTF-8 TZ=Europe/Berlin DISPLAY=:0 "$@"
}

running() { kill -0 "$1" 2>/dev/null; }

# Ends every process but this one. As root and in a single call: a visitor's process can neither kill the killer nor
# fork past it. If something is left all the same, end the container; Docker starts a new one.
stop_all() {
  for _ in {1..50}; do
    kill -9 -1 2>/dev/null || true
    sleep 0.2
    pgrep -u demo,rc,x >/dev/null && continue
    wait "$xvfb" "$desktop" "$rc" 2>/dev/null || true # gone, so this returns at once
    for user in demo rc x; do as "$user" ipcrm --all 2>/dev/null || true; done
    return
  done
  log "processes left over, ending the container"
  exit 1
}

start_desktop() {
  find /home/demo /tmp /dev/shm /run/rc /run/user -mindepth 1 -delete 2>/dev/null || true
  install -d -m 1777 /tmp/.X11-unix
  install -d -m 700 -o rc -g rc /run/rc
  install -d -m 700 -o demo -g demo /run/user
  # The files belong to demo; rc is in the group demo and moves files for the phone app.
  chown demo:demo /home/demo
  cp -R /usr/share/demo-home/. /home/demo/
  chown -R demo:demo /home/demo
  as demo bash -c 'chmod -R u=rwX,g=rwX,o= ~ && find ~ -type d -exec chmod g+s {} +'

  # The X server reads rc-cli's shared memory picture (another user's), hence ipc_owner; -ac: every user in here may
  # draw, and it listens on the local socket only.
  setpriv --reuid=x --regid=x --clear-groups --inh-caps=-all,+ipc_owner --ambient-caps=+ipc_owner --bounding-set=-all,+ipc_owner \
    env -i Xvfb :0 -screen 0 1920x1200x24 -ac -nolisten tcp -noreset -s 0 >/dev/null 2>&1 &
  xvfb=$!
  for _ in {1..50}; do [[ -S /tmp/.X11-unix/X0 ]] && break; sleep 0.1; done
  # Limits keep a runaway app from starving the X server and rc-cli.
  as demo XDG_RUNTIME_DIR=/run/user nice -n 5 choom -n 500 -- prlimit --nproc=170 --core=0 \
    dbus-run-session -- /usr/local/bin/demo-desktop >/dev/null 2>&1 &
  desktop=$!
}

start_rc() {
  rm -f "$STATE/registered" "$STATE/first" "$STATE/used"
  # rc-cli reads id and key from a pipe, once; they are never in a file that rc can read.
  [[ ! -f $IDENTITY ]] || { mkfifo -m 600 /run/rc/identity.json && chown rc:rc /run/rc/identity.json; }
  # The password goes through a file descriptor: command lines are visible to every user.
  as rc bash -c 'umask 007; RC_PASSWORD=$(cat <&3) exec "$@" 3<&-' - \
    rc-cli host --data /run/rc --name "Demo computer" --no-direct --downloads /home/demo/Downloads \
    3<"$SECRETS/password" > >(watch_rc) 2>&1 &
  rc=$!
  [[ ! -f $IDENTITY ]] || timeout 10 cp "$IDENTITY" /run/rc/identity.json || log "rc-cli didn't read its key"
  for _ in {1..60}; do [[ -f $STATE/registered ]] && break; sleep 0.5; done
  # The very first start made the id and key. Keep them, then take them out of rc's reach.
  if [[ ! -f $IDENTITY && -f $STATE/registered ]]; then
    install -m 600 /run/rc/identity.json "$IDENTITY.tmp" && mv "$IDENTITY.tmp" "$IDENTITY"
    log "new id saved"
  fi
  rm -f /run/rc/identity.json
}

in_use() { touch "$STATE/used" && { [[ -f $STATE/first ]] || touch "$STATE/first"; }; }

# Follows rc-cli's output. Viewers can put text into it (names, chat), so nothing here is trusted beyond "somebody was
# here"; names and the one-time password stay out of the log.
watch_rc() {
  while read -r line; do
    case $line in
      "relay: Online"*) touch "$STATE/registered" && log "relay online" ;;
      "session "*" started: "*) in_use && log "session started" ;;
      "session "*" ended: "*) in_use && log "session ended" ;;
    esac
  done
}

# Is a viewer connected? Then rc-cli has more than its one connection to the relay.
connected() {
  (($(awk -v uid="$(id -u rc)" '$4 == "01" && $8 == uid' /proc/net/tcp | wc -l) > 1))
}

age() { echo $(($(date +%s) - $(stat -c %Y "$1" 2>/dev/null || echo 0))); }

check_online() {
  local id
  id=$(sed -n 's/.*"id": *"\([0-9]*\)".*/\1/p' "$IDENTITY" 2>/dev/null) || return 0
  if as rc curl -fsS -m 10 "https://rc-relay.codext.de/v1/presence?ids=$id" 2>/dev/null | grep -q '"online":true'; then
    touch "$STATE/online"
  fi
}

# Why the computer should start over now, if it should.
reset_reason() {
  running "$xvfb" || { echo "X server ended" && return; }
  running "$desktop" || { echo "desktop ended" && return; }
  running "$rc" || { echo "rc-cli ended" && return; }
  (($(age "$STATE/started") < 300 || $(age "$STATE/online") < 300)) || { echo "offline for 5 minutes" && return; }
  [[ ! -f $STATE/first ]] || (($(age "$STATE/first") < 10800)) || { echo "3 hours after the first session" && return; }
  connected && in_use && return
  [[ ! -f $STATE/used ]] || (($(age "$STATE/used") < 1800)) || { echo "30 minutes after the last session" && return; }
  [[ $(date -u +%H) != 03 ]] || (($(age "$STATE/started") < 3600)) || echo "nightly reset"
}

trap 'stop_all; exit 0' TERM INT
rm -f "$STATE"/*
while :; do
  start_desktop
  start_rc
  touch "$STATE/started"
  log "desktop started"
  tick=0
  while reason=$(reset_reason) && [[ -z $reason ]]; do
    ((tick++ % 6)) || check_online
    sleep 10 & wait $!
  done
  log "reset: $reason"
  stop_all 2>/dev/null # bash reports every killed job
  sleep 2
done
