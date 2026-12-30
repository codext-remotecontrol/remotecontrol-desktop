#!/usr/bin/env bash
# The service for the login screen on a real systemd machine (.github/workflows/service.yml). It needs sudo and
# changes the machine: only for throwaway ones. The app is crates/rc-service/examples/service_probe.rs, except in
# `app`.
#
#   linux.sh packages       deb and rpm with the probe as the app, from the app's own bundle settings
#   linux.sh install        rights, settings, packages, AppImage
#   linux.sh login <dm>     a login screen of lightdm, sddm or gdm3, seen and used through rc-cli; sddm-wayland: refused
#   linux.sh app            the real app (out/*.deb) and a viewer that follows it from the desktop to LightDM and back
set -euo pipefail
cd "$(dirname "$0")/../.."
OUT="$PWD/out"
PROBE="$PWD/target/debug/examples/service_probe"
RC_CLI="$PWD/target/debug/rc-cli"
RELAY="$PWD/target/debug/rc-relay"
APP=/usr/bin/remotecontrol
BASE=/var/lib/remotecontrol-service
UNIT=/etc/systemd/system/remotecontrol.service
LAB=/opt/rctest
mkdir -p "$OUT"

step() { echo "== $* (${SECONDS} s)"; }

fail() {
  echo "::error::$*"
  exit 1
}

apt() { sudo env DEBIAN_FRONTEND=noninteractive NEEDRESTART_SUSPEND=1 apt-get "$@" >>"$OUT/apt.log" 2>&1; }

diagnostics() {
  local code=$?
  set +e
  sudo journalctl -b --no-pager >"$OUT/journal.log"
  cp "$LAB"/user/*.log "$OUT" 2>/dev/null
  sudo sh -c "cat /var/log/Xorg.*.log" >"$OUT/xorg.log" 2>/dev/null
  [ $code -ne 0 ] || return 0
  echo "::group::What the machine looks like"
  loginctl list-sessions
  head -50 /run/systemd/seats/* /run/systemd/sessions/* 2>/dev/null
  systemctl list-jobs --no-pager
  systemctl status remotecontrol.service display-manager.service --no-pager -l
  echo "foreground: $(cat /sys/class/tty/tty0/active)"
  sudo journalctl -b --no-pager -n 100 -u remotecontrol -u display-manager
  sudo sh -c "tail -n 40 $BASE/status.json $BASE/state/*.txt $BASE/state/host.*"
  tail -n 40 "$LAB"/user/*
  echo "::endgroup::"
}
trap diagnostics EXIT

wait_for() { # seconds, what, command...
  local end=$((SECONDS + $1)) what="$2"
  shift 2
  until "$@"; do
    [ $SECONDS -lt $end ] || fail "timed out waiting for: $what"
    sleep 0.3
  done
}

expect() { # what, expected text, command...
  local what="$1" want="$2" got
  shift 2
  got="$("$@" 2>&1)" || true
  echo "$what: $got"
  [[ "$got" == *"$want"* ]] || fail "$what: expected $want"
}

refused() { ! "$@" >/dev/null 2>&1 || fail "should not work: $*"; }

as_user() { sudo -u rctest "$@"; }

add_user() { # password
  sudo useradd -m -s /bin/bash rctest
  echo "rctest:$1" | sudo chpasswd
}

public_key() { sed -n 's/.*"publicKey": "\(.*\)".*/\1/p' "$BASE/install.json"; }

main_pid() { systemctl show -P MainPID remotecontrol; }

nothing_left() {
  local left
  left="$(ls -d "$BASE" "$UNIT" /etc/systemd/system/*/remotecontrol.service 2>/dev/null || true)"
  left+="$(pgrep -af -- '--service$|--login-host$' || true)"
  left+="$(systemctl list-units --all --no-legend remotecontrol.service)"
  [ -z "$left" ] || fail "left behind: $left"
}

make_appimage() { # file
  local dir
  dir="$(mktemp -d)"
  mkdir -p "$dir/app/usr/bin"
  cp "$PROBE" "$dir/app/usr/bin/remotecontrol"
  # Like Tauri's: AppRun starts the program inside.
  printf '#!/bin/sh\nexec "$APPDIR/usr/bin/remotecontrol" "$@"\n' >"$dir/app/AppRun"
  chmod +x "$dir/app/AppRun"
  printf '[Desktop Entry]\nType=Application\nName=RemoteControl\nExec=remotecontrol\nIcon=rc\nCategories=Utility;\n' \
    >"$dir/app/rc.desktop"
  cp apps/desktop/src-tauri/icons/128x128.png "$dir/app/rc.png"
  curl -fsSL --retry 3 -o "$dir/tool" \
    https://github.com/AppImage/appimagetool/releases/download/continuous/appimagetool-x86_64.AppImage
  chmod +x "$dir/tool"
  APPIMAGE_EXTRACT_AND_RUN=1 ARCH=x86_64 "$dir/tool" "$dir/app" "$1" >"$OUT/appimagetool.log" 2>&1 ||
    { cat "$OUT/appimagetool.log"; fail "appimagetool"; }
  chmod 755 "$1"
}

# ------------------------------------------------------------------------------------------------------ packages

packages() {
  mkdir -p target/release apps/desktop/dist "$OUT/pc"
  # All that bundling wants of the library's development package.
  printf 'libdir=/usr/lib/x86_64-linux-gnu\nName: x\nDescription: x\nVersion: 1\nLibs: -L${libdir}\n' \
    >"$OUT/pc/ayatana-appindicator3-0.1.pc"
  export PKG_CONFIG_PATH="$OUT/pc"
  (cd apps/desktop && pnpm install --frozen-lockfile --silent)
  for version in 9.0.0 9.0.1; do
    cp "$PROBE" target/release/remotecontrol
    (cd apps/desktop && pnpm exec tauri bundle --ci --bundles deb,rpm --config "{\"version\":\"$version\"}")
  done
  mv target/release/bundle/deb/*.deb target/release/bundle/rpm/*.rpm "$OUT/"
  ls "$OUT"
  dpkg-deb --field "$OUT"/*9.0.1*.deb Recommends
}

# ------------------------------------------------------------------------------------------------------- install

# Asks as the desktop would; nobody but the rule below can say yes on this machine.
allow_pkexec() {
  sudo tee /etc/polkit-1/rules.d/00-rctest.rules >/dev/null <<'RULE'
polkit.addRule(function (action, subject) {
  if (action.id == "org.freedesktop.policykit.exec" && subject.user == "rctest") return polkit.Result.YES;
});
RULE
  wait_for 10 "the polkit rule" as_user pkexec /bin/true
}

check_installed() { # how the unit starts the app
  expect "status" "foreign: false" as_user "$1" status
  systemctl is-active -q remotecontrol || fail "not running"
  systemctl is-enabled -q remotecontrol || fail "not enabled"
  expect "status and session, as the app asks every second" µs as_user "$1" cost
  as_user cat "$BASE/install.json"
  refused as_user cat "$BASE/key"
  refused as_user ls "$BASE/state"
  refused as_user touch "$BASE/x"
  refused cat "$BASE/inbox/config.sealed"
  expect "publish" ok as_user "$1" publish 123456789
}

install_all() {
  add_user "$(openssl rand -hex 12)"
  apt update
  apt install -y rpm pkexec
  systemd-analyze --version | head -1

  step "not from just anywhere"
  expect "status" 'Unsupported("Only the installed app' "$PROBE" status

  step "deb"
  sudo dpkg -i --force-depends "$OUT"/*9.0.0*.deb >/dev/null 2>&1 || true
  sudo mv /usr/bin/pkexec /usr/bin/pkexec.off
  expect "status without polkit" 'Unsupported("Install pkexec' as_user "$APP" status
  sudo mv /usr/bin/pkexec.off /usr/bin/pkexec
  expect "status" Off as_user "$APP" status
  expect "notes" "[]" as_user "$APP" notes
  expect "session outside of any desktop" Active as_user "$APP" session
  expect "install without a password prompt" "polkit authentication agent" as_user "$APP" install
  [ ! -e "$UNIT" ] || fail "installed without rights"
  allow_pkexec
  expect "install" ok as_user "$APP" install
  check_installed "$APP"
  expect "status for others" "foreign: true" "$APP" status
  expect "publishing as somebody else" "another user" "$APP" publish 987654321
  expect "read" 123456789 sudo "$APP" read
  systemd-analyze security remotecontrol --no-pager | tail -1

  step "installing again keeps the settings"
  local key pid
  key="$(public_key)"
  pid="$(main_pid)"
  expect "install" ok as_user "$APP" install
  [ "$(public_key)" = "$key" ] || fail "new key"
  [ "$(main_pid)" != "$pid" ] || fail "still the old process"
  expect "read" 123456789 sudo "$APP" read

  step "a killed service comes back"
  expect "status" "running: true" as_user "$APP" status
  sudo systemctl kill -s KILL remotecontrol
  wait_for 10 "the restart" systemctl is-active -q remotecontrol
  sudo systemctl stop remotecontrol
  expect "status" "running: false" as_user "$APP" status
  sudo systemctl start remotecontrol

  step "deb: update, then remove"
  sudo dpkg -i --force-depends "$OUT"/*9.0.1*.deb >/dev/null 2>&1 || true
  [ "$(dpkg-query -W -f '${Version}' remote-control)" = 9.0.1 ] || fail "no update"
  check_installed "$APP"
  sudo dpkg -r remote-control
  nothing_left

  step "rpm: update, then remove"
  sudo rpm -i --nodeps "$OUT"/*9.0.0*.rpm
  expect "install" ok as_user "$APP" install
  sudo rpm -U --nodeps "$OUT"/*9.0.1*.rpm
  check_installed "$APP"
  sudo rpm -e "$(rpm -qp --qf '%{NAME}' "$OUT"/*9.0.1*.rpm)"
  nothing_left

  step "AppImage"
  local image=/home/rctest/RemoteControl.AppImage
  make_appimage "$OUT/probe.AppImage"
  sudo install -o rctest -m 755 "$OUT/probe.AppImage" "$image"
  rm "$OUT/probe.AppImage"
  expect "status" Off as_user "$image" status
  expect "install" ok as_user "$image" install
  check_installed "$image"
  expect "read" 123456789 sudo "$image" read
  wait_for 10 "the service in it" pgrep -f "^$BASE/state/appimage_extracted_.*--service"
  expect "owner of the copy" "root 755" stat -c '%U %a' "$BASE/RemoteControl.AppImage"
  expect "install again" ok as_user "$image" install
  expect "uninstall" ok as_user "$image" uninstall
  nothing_left

  step "AppImage without FUSE"
  expect "install" ok as_user env APPIMAGE_EXTRACT_AND_RUN=1 "$image" install
  check_installed "$image"
  expect "uninstall" ok as_user env APPIMAGE_EXTRACT_AND_RUN=1 "$image" uninstall
  nothing_left
  ls -d /var/lib/appimage_extracted_* 2>/dev/null && fail "unpacked files left"
  step "done"
}

# --------------------------------------------------------------------------------------------------------- login

on_screen() { # what logind says about seat0
  local id
  id="$(sed -n 's/^ACTIVE=//p' /run/systemd/seats/seat0 2>/dev/null)"
  [ -n "$id" ] && sed -n 's/^\(USER\|CLASS\|TYPE\)=//p' "/run/systemd/sessions/$id" 2>/dev/null | tr '\n' ' '
}

greeter_on_screen() {
  if systemctl is-active -q sddm; then
    # SDDM leaves changing the console to its display server, which doesn't do it without real graphics.
    local file
    file="$(grep -ls CLASS=greeter /run/systemd/sessions/* | tail -1)"
    [ -n "$file" ] && sudo chvt "$(sed -n 's/^VTNR=//p' "$file")"
  fi
  [[ "$(on_screen)" == *greeter* ]]
}
user_on_screen() { [[ "$(on_screen)" == "rctest "*user* ]]; }
probe_says() { sudo grep -q "$1" "$BASE/state/probe.txt" 2>/dev/null; }
hosting() { probe_says '^pid=' && ! probe_says '^stopped' && pgrep -f -- '--login-host$' >/dev/null; }
hosting_anew() { hosting && ! probe_says "^pid=$1\$"; }
not_hosting() { ! pgrep -f -- '--login-host$' >/dev/null; }
host_pid() { sudo sed -n 's/^pid=//p' "$BASE/state/probe.txt"; }
online() { sudo grep -q 'relay: Online' "$BASE/state/host.err" 2>/dev/null; }
desktop_says() { [ "$(cat "$LAB/user/own" 2>/dev/null)" = "$1" ] && [ "$(cat "$LAB/user/app" 2>/dev/null)" = "$1" ]; }

viewer() { # name, arguments for rc-cli connect...
  local name="$1"
  shift
  "$RC_CLI" connect "$ID" --synthetic --frames "${FRAMES:-1}" --timeout 40 --wait-online 20 --json \
    --screenshot "$OUT/$name.png" "$@" | tee "$OUT/$name.json" || fail "viewer: $name"
}

picture() { # name: the viewer's picture shows something (an empty screen makes a PNG of 22 KB)
  (viewer "$1") >"$OUT/viewer.log" 2>&1 && [ "$(stat -c %s "$OUT/$1.png")" -gt 25000 ]
}

log_in() { # name, password: types it at the login screen; a quick login ends the host before the viewer is done
  (viewer "$1" --type "$2"$'\n') >"$OUT/viewer.log" 2>&1 || true
  cat "$OUT/$1.json"
  wait_for 25 "the desktop of the user" user_on_screen
}

prepare_desktop() {
  # GitHub's images set the runner's own folders for every session.
  sudo sed -i '/^XDG_/d' /etc/environment
  sudo mkdir -p "$LAB/user"
  sudo chmod 755 "$LAB"
  sudo chown rctest "$LAB/user"
  sudo install -m 755 "$RC_CLI" "$LAB/rc-cli"
  # The test user's desktop. The app runs in it twice: started by the session itself, and like GNOME and KDE do it,
  # by the user's systemd.
  sudo tee "$LAB/session" >/dev/null <<SESSION
#!/bin/bash
cd "$LAB/user"
xsetroot -solid steelblue
xterm &
systemd-run --user --collect -E DISPLAY="\$DISPLAY" --working-directory="$LAB/user" "$LAB/say" app
"$LAB/say" own &
while [ ! -e logout ]; do
  [ -e switch ] && rm switch && dm-tool switch-to-greeter
  sleep 0.3
done
rm logout
SESSION
  sudo tee "$LAB/say" >/dev/null <<SAY
#!/bin/bash
while sleep 0.3; do $APP session >"\$1.new" && mv "\$1.new" "\$1"; done
SAY
  # What the login screen host runs: a real host, and once a restart, which reboot.target below makes harmless.
  sudo tee "$LAB/host" >/dev/null <<HOST
#!/bin/bash
cd "$BASE/state"
umask 077
[ -e restart.txt ] || $APP restart >restart.txt 2>&1
RC_PASSWORD="\$(cat password)" exec "$LAB/rc-cli" host --data cli --name login >host.log 2>host.err
HOST
  sudo chmod 755 "$LAB/session" "$LAB/say" "$LAB/host"
  sudo mkdir -p /usr/share/xsessions
  sudo tee /usr/share/xsessions/rctest.desktop >/dev/null <<DESKTOP
[Desktop Entry]
Name=rctest
Exec=$LAB/session
Type=Application
DESKTOP
}

prepare_screen() {
  sudo mkdir -p /etc/X11
  sudo tee /etc/X11/xorg.conf >/dev/null <<'XORG'
Section "Device"
  Identifier "dummy"
  Driver "dummy"
  VideoRam 65536
EndSection
Section "Monitor"
  Identifier "monitor"
  HorizSync 5-1000
  VertRefresh 5-200
  Modeline "1280x800" 83.50 1280 1352 1480 1680 800 803 809 831 -hsync +vsync
EndSection
Section "Screen"
  Identifier "screen"
  Device "dummy"
  Monitor "monitor"
  DefaultDepth 24
  SubSection "Display"
    Depth 24
    Modes "1280x800"
    Virtual 1280 800
  EndSubSection
EndSection
XORG
}

prepare_dm() {
  case "$1" in
    lightdm)
      packages=(lightdm lightdm-gtk-greeter)
      sudo mkdir -p /etc/lightdm/lightdm.conf.d /var/lib/lightdm/.cache/lightdm-gtk-greeter
      printf '[LightDM]\nlogind-check-graphical=false\n[Seat:*]\ngreeter-session=lightdm-gtk-greeter\nuser-session=rctest\n' |
        sudo tee /etc/lightdm/lightdm.conf.d/50-rctest.conf >/dev/null
      printf '[greeter]\nlast-user=rctest\nlast-session=rctest\n' |
        sudo tee /var/lib/lightdm/.cache/lightdm-gtk-greeter/state >/dev/null
      ;;
    sddm)
      packages=(sddm)
      sudo mkdir -p /etc/sddm.conf.d /var/lib/sddm
      printf '[General]\nDisplayServer=x11\n' | sudo tee /etc/sddm.conf.d/rctest.conf >/dev/null
      printf '[Last]\nUser=rctest\nSession=/usr/share/xsessions/rctest.desktop\n' |
        sudo tee /var/lib/sddm/state.conf >/dev/null
      ;;
    sddm-wayland)
      packages=(sddm weston qtwayland5)
      sudo mkdir -p /etc/sddm.conf.d
      printf '[General]\nDisplayServer=wayland\n[Wayland]\nCompositorCommand=weston --backend=headless\n' |
        sudo tee /etc/sddm.conf.d/rctest.conf >/dev/null
      ;;
    gdm3)
      packages=(gdm3)
      sudo mkdir -p /etc/gdm3 /var/lib/AccountsService/users
      printf '[daemon]\nWaylandEnable=false\n' | sudo tee /etc/gdm3/custom.conf >/dev/null
      printf '[User]\nSession=rctest\nXSession=rctest\nSystemAccount=false\n' |
        sudo tee /var/lib/AccountsService/users/rctest >/dev/null
      # The images' own users out of the list, so that Enter picks ours.
      for user in $(awk -F: '$3 >= 1000 && $1 != "rctest" { print $1 }' /etc/passwd); do
        printf '[User]\nSystemAccount=true\n' | sudo tee "/var/lib/AccountsService/users/$user" >/dev/null
      done
      ;;
    *) fail "unknown display manager $1" ;;
  esac
  apt update
  apt install -y --no-install-recommends -o Dpkg::Options::=--force-confold xserver-xorg \
    xserver-xorg-video-dummy x11-xserver-utils xterm dbus-user-session "${packages[@]}" ||
    { tail -30 "$OUT/apt.log"; fail "packages"; }
  for state in /var/lib/lightdm /var/lib/sddm; do
    [ ! -d "$state" ] || sudo chown -R "$(basename "$state"):" "$state"
  done
}

login() {
  local dm="$1" password pid
  password="$(openssl rand -hex 8)"
  RC_PASSWORD="$(openssl rand -hex 16)"
  export RC_PASSWORD
  add_user "$password"
  prepare_desktop
  prepare_screen
  step "packages"
  prepare_dm "$dm"
  printf '[Unit]\nDescription=Not a restart\nDefaultDependencies=no\n' |
    sudo tee /etc/systemd/system/reboot.target >/dev/null
  sudo systemctl daemon-reload

  step "the service, then the login screen"
  sudo timeout 100 systemctl stop display-manager || fail "stopping $dm"
  sudo install -m 755 "$PROBE" "$APP"
  sudo timeout 30 "$APP" --service-install "$(id -u rctest)" || fail "installing"
  echo "$RC_PASSWORD" | sudo tee "$BASE/state/password" >/dev/null
  echo "$LAB/host" | sudo tee "$BASE/state/exec" >/dev/null
  sudo timeout 60 systemctl start display-manager || fail "starting $dm"
  wait_for 40 "a login screen" greeter_on_screen
  on_screen
  echo
  if [ "$dm" = sddm-wayland ]; then
    wait_for 10 "the report" grep -qs "runs on Wayland" "$BASE/status.json"
    cat "$BASE/status.json"
    not_hosting || fail "a host on Wayland"
    expect "notes" "[WaylandLogin]" "$APP" notes
    return
  fi
  wait_for 25 "the login screen host" hosting
  sudo cat "$BASE/state/probe.txt"
  probe_says '^uid=0$' || fail "not root"
  probe_says '^XAUTHORITY=/' || fail "no X authority"
  expect "notes" "[]" "$APP" notes
  wait_for 10 "the answer to restart" sudo test -s "$BASE/state/restart.txt"
  expect "restart" ok sudo cat "$BASE/state/restart.txt"
  systemctl is-active reboot.target

  step "seeing it"
  wait_for 40 "the relay" online
  ID="$(sudo sed -n 's/.*"id": *"\([0-9]*\)".*/\1/p' "$BASE/state/cli/identity.json")"
  wait_for 60 "the login screen in the viewer" picture "login-$dm"
  cat "$OUT/login-$dm.json"
  cat "$BASE/status.json"
  echo

  step "logging in"
  [ "$dm" != gdm3 ] || viewer "user-$dm" --type $'\n'
  log_in "typed-$dm" "$password"
  wait_for 6 "the login screen host to stop" not_hosting
  probe_says '^stopped' || fail "the host was killed, not stopped"
  wait_for 10 "Active on the desktop" desktop_says Active

  if [ "$dm" = lightdm ]; then
    step "an update while someone is logged in, then the login screen over the desktop"
    pid="$(main_pid)"
    sudo install -m 755 "$PROBE" "$APP.new"
    sudo mv "$APP.new" "$APP"
    sudo touch "$LAB/user/switch"
    wait_for 20 "the login screen" greeter_on_screen
    wait_for 20 "the login screen host" hosting
    probe_says '^DISPLAY=:1$' || fail "not on the new display"
    [ "$(main_pid)" = "$pid" ] || fail "the service was away"
    expect "the program of the service" "$APP" sudo readlink "/proc/$pid/exe"
    [ "$(sudo readlink "/proc/$pid/exe")" = "$APP" ] || fail "still the old program"
    wait_for 5 "Background on the desktop" desktop_says Background

    step "a host that dies is started again"
    pid="$(host_pid)"
    sudo kill -9 "$pid"
    wait_for 10 "a new host" hosting_anew "$pid"

    step "back to the desktop"
    wait_for 40 "the relay" online
    sleep 2
    log_in "unlock-$dm" "$password"
    wait_for 6 "the login screen host to stop" not_hosting
    wait_for 5 "Active on the desktop" desktop_says Active
  fi

  step "logging out"
  sudo touch "$LAB/user/logout"
  wait_for 25 "the login screen" greeter_on_screen
  wait_for 25 "the login screen host" hosting

  step "uninstalling at the login screen"
  sudo "$APP" --service-uninstall
  nothing_left

  if [ "$dm" = lightdm ]; then
    step "the AppImage at the login screen"
    make_appimage "$OUT/probe.AppImage"
    sudo install -m 755 "$OUT/probe.AppImage" "$LAB/"
    rm "$OUT/probe.AppImage"
    sudo "$LAB/probe.AppImage" --service-install "$(id -u rctest)"
    wait_for 25 "the login screen host" hosting
    sudo readlink "/proc/$(host_pid)/exe" | tee "$OUT/appimage.txt"
    grep -q "^$BASE/state/" "$OUT/appimage.txt" || fail "not the service's copy"
    sudo "$LAB/probe.AppImage" --service-uninstall
    nothing_left
  fi
  step "done"
}

# ----------------------------------------------------------------------------------------------------------- app

followed() { # how often the follower has connected so far, how often it was told to wait for the other host
  [ "$(grep -c 'status: Connected' "$OUT/follow.log")" -ge "$1" ] &&
    [ "$(grep -c 'status: Switching' "$OUT/follow.log")" -ge "$2" ]
}

login_host_online() { grep -qs '"online":true' "$BASE/status.json" && ! not_hosting; }

in_session() { # runs in the desktop session of the test user
  echo "$1" | sudo tee "$LAB/user/do.new" >/dev/null
  sudo mv "$LAB/user/do.new" "$LAB/user/do"
}

# At least so many processes of ours block sleep and the lid.
inhibitors() {
  [ "$(systemd-inhibit --list --no-legend | grep RemoteControl | grep -c handle-lid-switch)" -ge "$1" ]
}

app() {
  local password data=/home/rctest/.local/share/de.codext.remotecontrol
  password="$(openssl rand -hex 8)"
  RC_PASSWORD="$(openssl rand -hex 16)"
  export RC_PASSWORD RC_RELAY=ws://127.0.0.1:8080
  add_user "$password"
  prepare_desktop
  prepare_screen
  sudo tee "$LAB/session" >/dev/null <<SESSION
#!/bin/bash
cd "$LAB/user"
xsetroot -solid steelblue
xterm -geometry 40x6+10+10 -e 'while date +%N; do sleep 0.05; done' &
RUST_LOG=warn,remotecontrol_lib=info,rc_engine=info $APP >>app.log 2>&1 &
while [ ! -e logout ]; do
  [ -e do ] && mv do doing && bash doing >>do.log 2>&1
  sleep 0.3
done
rm logout
SESSION
  step "packages"
  prepare_dm lightdm
  apt install -y --no-install-recommends "$OUT"/*.deb pkexec || { tail -30 "$OUT/apt.log"; fail "the app"; }
  allow_pkexec
  as_user mkdir -p "$data"
  echo "{\"relayUrl\":\"$RC_RELAY\",\"deviceName\":\"rctest\",\"language\":\"en\",\"autoUpdate\":false,\"keepAwake\":true}" |
    as_user tee "$data/settings.json" >/dev/null
  echo "{\"permanent-password\":\"$RC_PASSWORD\"}" | as_user tee "$data/secrets.json" >/dev/null
  "$RELAY" --bind 127.0.0.1:8080 --ephemeral >"$OUT/relay.log" 2>&1 &

  step "the app on the desktop"
  sudo timeout 60 systemctl stop display-manager || fail "stopping lightdm"
  printf '[Seat:*]\nautologin-user=rctest\n' | sudo tee /etc/lightdm/lightdm.conf.d/60-login.conf >/dev/null
  sudo timeout 60 systemctl start display-manager || fail "starting lightdm"
  wait_for 40 "the desktop" user_on_screen
  wait_for 30 "the app's identity" sudo test -s "$data/identity.json"
  ID="$(sudo sed -n 's/.*"id": *"\([0-9]*\)".*/\1/p' "$data/identity.json")"
  FRAMES=60 viewer app-desktop
  "$RC_CLI" connect "$ID" --synthetic --reconnect --frames 1000000 --timeout 600 >"$OUT/follow.log" 2>&1 &
  wait_for 20 "the viewer that follows" followed 1 0

  step "turning it on"
  in_session 'pkexec --disable-internal-agent /usr/bin/remotecontrol --service-install $(id -u)'
  wait_for 20 "the app's settings for the service" sudo test -s "$BASE/inbox/config.sealed"
  systemctl is-active remotecontrol

  # A closed lid would suspend the computer in the first moment without an inhibitor.
  wait_for 20 "sleep blocked by app and service" inhibitors 2
  (while [ ! -e "$OUT/awake.stop" ]; do
    inhibitors 1 || date +%T.%N >>"$OUT/awake.gaps"
    sleep 0.1
  done) &

  step "logging out"
  sudo touch "$LAB/user/logout"
  wait_for 25 "the login screen" greeter_on_screen
  wait_for 25 "the login screen host" login_host_online
  wait_for 40 "the viewer at the login screen" followed 2 0

  step "the login screen"
  wait_for 60 "the login screen in the viewer" picture app-login
  cat "$OUT/app-login.json"
  expect "a wrong password" '"connected":false' env RC_PASSWORD=wrong "$RC_CLI" connect "$ID" --synthetic \
    --timeout 20 --json
  expect "a file" '"status":"failed"' "$RC_CLI" connect "$ID" --synthetic --frames 1 --timeout 20 --json \
    --send-file README.md

  step "logging in"
  FRAMES=200 viewer app-typed --reconnect --type "$password"$'\n'
  user_on_screen || fail "not logged in"
  not_hosting || fail "two hosts"
  wait_for 30 "the viewer on the desktop" followed 3 1

  step "the login screen over the desktop, and back"
  in_session 'dm-tool switch-to-greeter'
  wait_for 20 "the login screen" greeter_on_screen
  wait_for 25 "the login screen host" login_host_online
  wait_for 40 "the viewer at the login screen" followed 4 2
  FRAMES=200 viewer app-unlock --reconnect --type "$password"$'\n'
  wait_for 40 "the viewer on the desktop" followed 5 3
  ! sudo journalctl -b -u remotecontrol | grep "did not end in time" || fail "the host had to be killed"

  inhibitors 2 || fail "sleep is not blocked any more"
  touch "$OUT/awake.stop"
  [ ! -e "$OUT/awake.gaps" ] || fail "sleep was not blocked at $(head -3 "$OUT/awake.gaps")"

  step "removing the package"
  apt remove -y remote-control || fail "removing"
  nothing_left
  step "done"
}

case "${1:-}" in
  packages) packages ;;
  app) app ;;
  install) install_all ;;
  login) login "${2:?display manager}" ;;
  *) sed -n '2,10p' "$0" && exit 2 ;;
esac
