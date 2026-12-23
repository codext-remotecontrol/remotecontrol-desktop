#!/bin/sh
# Before the package goes (deb: $1 is "remove"; rpm: $1 is 0, the number of versions that stay), not on updates:
# takes the service for the login screen with it.
case "$1" in
  remove | 0)
    if [ -e /etc/systemd/system/remotecontrol.service ]; then
      /usr/bin/remotecontrol --service-uninstall || true
    fi
    ;;
esac
exit 0
