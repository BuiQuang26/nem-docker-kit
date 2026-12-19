#!/bin/sh
# Start the local test host and seed sample containers.
#   ./dev/test-server/up.sh                 # fast local host
#   NETEM_DELAY=100ms ./dev/test-server/up.sh   # simulate ~100 ms RTT
#   ALLOW_FORWARDING=no ./dev/test-server/up.sh # force the dial-stdio fallback
set -e
cd "$(dirname "$0")"

mkdir -p keys
if [ ! -f keys/id_ed25519 ]; then
  ssh-keygen -q -t ed25519 -N "" -C "nem-test-server" -f keys/id_ed25519
  echo "generated keys/id_ed25519"
fi

docker compose up -d --build --force-recreate

printf "waiting for sshd"
i=0
until nc -z 127.0.0.1 2222 2>/dev/null; do
  i=$((i + 1))
  [ "$i" -gt 60 ] && { echo " timeout" >&2; exit 1; }
  printf "."
  sleep 1
done
echo " ok"

docker compose exec -T test-server /seed/seed.sh

cat <<EOF

Test host ready:
  ssh -i $(pwd)/keys/id_ed25519 -p 2222 deploy@127.0.0.1 docker ps
EOF
