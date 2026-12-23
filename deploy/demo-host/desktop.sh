#!/bin/bash
# The demo user's session (started by entrypoint.sh inside dbus-run-session).
umask 007 # rc-cli moves files here through the group
export XDG_CURRENT_DESKTOP=XFCE XDG_CONFIG_DIRS=/etc/xdg GSETTINGS_BACKEND=keyfile NO_AT_BRIDGE=1 GTK_A11Y=none \
  GSK_RENDERER=cairo SAL_USE_VCLPLUGIN=gtk3
cd ~ || exit

keep() { while :; do "$@"; sleep 1; done & }

keep xfsettingsd --disable-wm-check
sleep 1
keep xfwm4
keep xfdesktop
keep xfce4-panel
sleep 2

place() { # <window title> <x,y,width,height>
  for _ in {1..40}; do
    wmctrl -r "$1" -e "0,$2" && return
    sleep 0.25
  done
}

thunar ~/Pictures &
place Pictures 1040,190,820,620
mousepad ~/Documents/Welcome.txt &
place Welcome 190,80,800,760
wait
