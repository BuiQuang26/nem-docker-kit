#!/bin/sh
# Creates sample containers inside the test host (idempotent).
set -e

i=0
until docker info >/dev/null 2>&1; do
  i=$((i + 1))
  [ "$i" -gt 60 ] && { echo "dockerd did not start" >&2; exit 1; }
  sleep 1
done

# The sample stack lives in deploy's home so the app can edit its files.
# Seeding resets them (and drops the app's backups).
dir=/home/deploy/shop-api
cur=$(docker inspect -f '{{index .Config.Labels "com.docker.compose.project.working_dir"}}' shop-api-web-1 2>/dev/null || true)
if [ -n "$cur" ] && [ "$cur" != "$dir" ]; then
  docker compose -p shop-api down
fi
rm -rf "$dir/.nem-backup"
install -d -o deploy -g deploy "$dir"
install -m 644 -o deploy -g deploy /seed/compose.yml "$dir/compose.yml"
printf '# Read by compose.yml\nWEB_PORT=8080\n' > "$dir/.env"
chown deploy:deploy "$dir/.env"
chmod 600 "$dir/.env"
docker compose -f "$dir/compose.yml" up -d

# A standalone container that failed, like a broken nightly job.
docker rm -f backup-nightly >/dev/null 2>&1 || true
docker run --name backup-nightly alpine:3 sh -c 'echo "backup failed" >&2; exit 1' || true

# A named volume no container uses any more.
docker volume create old-data >/dev/null

# A network nothing uses any more, with a subnet set by hand.
docker network inspect old-net >/dev/null 2>&1 ||
  docker network create --subnet 10.89.0.0/24 old-net >/dev/null

docker ps -a --format 'table {{.Names}}\t{{.Status}}\t{{.Image}}'
