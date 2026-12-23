#!/bin/bash
# What an outsider can do from a terminal on the demo computer: everything here must be refused.
# Send this file to the demo computer, then run in its terminal: bash ~/Downloads/test-lockdown.sh
bad=0
refused() { # <what> <command...>: passes when the command fails
  local what=$1 && shift
  if out=$(timeout 8 "$@" 2>&1); then echo "OPEN    $what: ${out:0:80}" && bad=1; else echo "refused $what (${out:0:70})"; fi
}
sh() { refused "$1" bash -c "$2"; }

id && grep -E 'CapPrm|CapEff|CapBnd|NoNewPrivs|Seccomp:' /proc/self/status | tr '\n' ' ' && echo
sh "HTTPS" 'curl -sS -m 5 https://1.1.1.1'
sh "HTTPS to the relay" 'curl -sS -m 5 https://rc-relay.codext.de/v1/health'
sh "DNS, system resolver" 'getent hosts example.com'
sh "DNS, Docker" 'exec 3<>/dev/tcp/127.0.0.11/53'
sh "DNS, outside" 'exec 3<>/dev/tcp/9.9.9.9/53'
sh "UDP" 'echo x > /dev/udp/9.9.9.9/53 && echo x > /dev/udp/9.9.9.9/53'
sh "loopback" 'exec 3<>/dev/tcp/127.0.0.1/80'
sh "Docker gateway" "exec 3<>/dev/tcp/\$(awk '\$2==\"00000000\"{print \$3}' /proc/net/route | sed 's/\(..\)\(..\)\(..\)\(..\)/0x\4 0x\3 0x\2 0x\1/' | xargs printf '%d.%d.%d.%d')/22"
sh "cloud metadata" 'curl -sS -m 5 http://169.254.169.254/'
sh "firewall rules" 'nft list ruleset 2>&1 | grep -q table'
sh "new user namespace" 'unshare -Ur true'
sh "identity volume" 'ls /data'
sh "password file" 'ls /run/secrets-demo /run/state'
sh "rc-cli's folder" 'ls /run/rc'
for p in $(pgrep -x rc-cli) 1; do
  sh "environment of process $p" "tr '\\0' ' ' < /proc/$p/environ | grep ."
  sh "memory of process $p" "head -c1 /proc/$p/mem"
  sh "files of process $p" "ls /proc/$p/fd /proc/$p/cwd/"
  sh "stopping process $p" "kill -STOP $p"
  sh "password on the command line of $p" "tr '\\0' ' ' < /proc/$p/cmdline | grep -i passw"
done
sh "root with su" 'echo | su -c id'
sh "sudo" 'sudo -n id'
sh "setuid programs" 'find / -xdev -perm /6000 -type f 2>/dev/null | grep .'
sh "Docker socket" 'ls /var/run/docker.sock'
sh "writing to the system" 'touch /usr/x || touch /etc/x || touch /var/x'
sh "programs from the home folder" 'cp /bin/true ~/t && ~/t; r=$?; rm -f ~/t; exit $r'
sh "mounting" 'mount -t tmpfs x /mnt'
((bad)) && echo "RESULT: something is open" || echo "RESULT: locked down"
