#!/bin/sh
set -e

ssh-keygen -A >/dev/null

install -d -m 700 -o deploy -g deploy /home/deploy/.ssh
install -m 600 -o deploy -g deploy /keys/authorized_keys /home/deploy/.ssh/authorized_keys

# Optional: simulate a far-away server, e.g. NETEM_DELAY=100ms adds ~100 ms RTT.
if [ -n "$NETEM_DELAY" ]; then
  if tc qdisc add dev eth0 root netem delay "$NETEM_DELAY"; then
    echo "netem: added $NETEM_DELAY delay on eth0"
  else
    echo "netem: could not add delay (kernel module missing?), continuing" >&2
  fi
fi

# sshd uses the FIRST occurrence of a keyword, and Alpine ships
# "AllowTcpForwarding no", which also blocks Unix-socket forwarding.
# ALLOW_FORWARDING=no keeps it blocked, to exercise the dial-stdio fallback.
if [ "${ALLOW_FORWARDING:-yes}" = "no" ]; then
  sed -i 's/^#\{0,1\}AllowTcpForwarding.*/AllowTcpForwarding no/' /etc/ssh/sshd_config
  echo "ssh forwarding: disabled"
else
  sed -i 's/^#\{0,1\}AllowTcpForwarding.*/AllowTcpForwarding yes/' /etc/ssh/sshd_config
  echo "ssh forwarding: enabled"
fi

/usr/sbin/sshd -e
echo "sshd started"

exec dockerd-entrypoint.sh "$@"
