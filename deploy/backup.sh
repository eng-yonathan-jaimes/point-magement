#!/bin/sh
# An hourly copy of the event's database, kept KEEP_DAYS days in
# deploy/backups on the VPS. Copy that folder off the machine as well: a
# backup on the same disk does not survive losing the disk.
#
# Restore one with (see deploy/README.md):
#   pg_restore --clean --if-exists --no-owner -d point_management puntos-….dump
set -eu

while true; do
    stamp=$(date -u +%Y%m%d-%H%M)
    file="/backups/puntos-$stamp.dump"
    # Written aside first, so a failed copy never looks like a good one.
    if pg_dump --format=custom --file="$file.tmp"; then
        mv "$file.tmp" "$file"
        echo "backup $file"
    else
        rm -f "$file.tmp"
        echo "backup FAILED at $stamp" >&2
    fi
    find /backups -name 'puntos-*.dump' -mtime +"$KEEP_DAYS" -delete
    sleep 3600
done
