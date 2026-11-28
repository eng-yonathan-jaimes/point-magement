#!/bin/sh
# Run on the VPS after new code has been unpacked over the old, by
# deploy/update.ps1 or by hand:
#
#   sh /opt/puntos/deploy/apply-update.sh
#
# Takes a backup, rebuilds and restarts what changed, and checks the
# server answers. The backup's name is printed: it is the one to go back
# to if the update goes wrong (docs/local_server.md, "If it goes wrong").
set -eu
cd "$(dirname "$0")"

if [ ! -f .env ]; then
    echo "deploy/.env is missing. Copy .env.example to .env and fill it in (deploy/README.md, section 2)." >&2
    exit 1
fi

# A backup from just before the update. Named like the hourly ones, so it
# is deleted with them. Skipped on the very first start, when there is no
# database yet.
if docker compose ps --status running --services 2>/dev/null | grep -qx db; then
    mkdir -p backups
    file="backups/puntos-$(date -u +%Y%m%d-%H%M).dump"
    docker compose exec -T db pg_dump -U pm_owner -Fc point_management > "$file.tmp"
    mv "$file.tmp" "$file"
    echo "Backup before the update: deploy/$file"
else
    echo "The database is not running yet, so there is nothing to back up."
fi

if ! docker compose up -d --build; then
    echo "The update did not start. If the migrations failed, this says why:" >&2
    docker compose logs --tail 20 migrate >&2 || true
    exit 1
fi
docker compose ps

domain=$(grep '^DOMAIN=' .env | cut -d= -f2-)
echo "Waiting for https://$domain/health ..."
tries=0
until curl -fsS --max-time 5 "https://$domain/health"; do
    tries=$((tries + 1))
    if [ "$tries" -ge 30 ]; then
        echo "The server does not answer. Look at: docker compose logs api web" >&2
        exit 1
    fi
    sleep 2
done
echo
