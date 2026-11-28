# Running the event's server

Everything the event needs on one VPS, started with Docker Compose:
PostgreSQL, the API, Caddy for HTTPS with the admin panel, and hourly
backups. Written for whoever sets up the server; about an hour the first
time, most of it waiting for the build.

## 1. What to get

- **A VPS** running Ubuntu 24.04 LTS, with 2 vCPUs and 2 to 4 GB of RAM.
  A few hundred participants and 20 phones fit comfortably.
- **A domain name**, or a subdomain of one you have, such as
  `puntos.example.org`. Create an **A record** pointing at the VPS's IP
  address, and wait until `ping puntos.example.org` answers from that IP.
  Caddy cannot get the certificate before that.

## 2. Prepare the machine

```sh
ssh root@puntos.example.org
curl -fsSL https://get.docker.com | sh          # Docker and Compose
ufw allow 22,80,443/tcp && ufw allow 443/udp && ufw enable
git clone <this repository> /opt/puntos         # or copy it over
cd /opt/puntos/deploy
cp .env.example .env
nano .env
```

In `.env`:

- `DOMAIN`: the address from step 1.
- `DB_OWNER_PASSWORD` and `API_DB_PASSWORD`: two different values from
  `openssl rand -hex 32`. Letters and digits only: they go inside a
  database address, where a `/`, `@` or `:` breaks it and the API stops
  with "invalid port number".
- `CHIP_KEY`: **the same key the phones are built with** (`pm.chipKey` in
  `apps/android/local.properties`, also `CHIP_KEY` in the repository's own
  `.env`). With any other key, no chip or QR code made so far can be read.

## 3. Start it

```sh
docker compose up -d --build
docker compose ps        # db, api, web and backup up; migrate exited 0
```

The first build takes ten minutes or more. Then create the first admin, who
creates everyone else from the panel:

```sh
docker compose run --rm -e PM_ADMIN_PASSWORD='at-least-8-chars' api pm-server create-admin admin
```

Check `https://puntos.example.org/health` answers `"status":"ok"`, then
open `https://puntos.example.org` and log in.

## 4. Point the apps at it

- **Phones:** in `apps/android/local.properties`, set
  `pm.serverUrl=https://puntos.example.org`, then build the release app
  (see docs/development.md, "Android"). Release builds only speak HTTPS.
- **Windows:** `VITE_API_URL=https://puntos.example.org npx tauri build`
  in `apps/windows` (see docs/development.md, "The Windows installer").
- **Browser:** nothing to do; the panel is at the domain itself, and the
  public leaderboard at `https://puntos.example.org/#/tablero`.

## 5. Before the event: the load test

Run it against the new server **before the event's real data goes in**, then
start again from empty:

```sh
# from a PC, with the admin created in step 3
cargo run --release --manifest-path crates/server/Cargo.toml --features loadtest --bin loadtest -- \
  --server https://puntos.example.org --password '…' --phones 50 --seconds 90
# then, on the VPS: wipe it all and start fresh
docker compose down -v && docker compose up -d
```

Without `--database-url` it checks speed and refusals but not the point
rules; those it checks are the same as on a development PC, where they
passed.

## 6. Day to day

- **Update** after changes: from the development PC,
  `.\deploy\update.ps1 -Server root@puntos.example.org`. It copies the
  code here, takes a backup, rebuilds and restarts. The migrations run
  first on their own, as the database owner. To try a change on your PC
  first, on a copy of this server's data, and to go back if an update goes
  wrong, see docs/local_server.md, section 5.
- **Logs:** `docker compose logs -f api` (or `web`, `db`, `backup`).
- **Check the points ledger** at any time:
  `docker compose exec db psql -U pm_owner -d point_management -c 'SELECT * FROM check_invariants();'`
  No rows means the ledger, the totals and the rankings agree.

## 7. Backups

A copy of the database is written every hour to `deploy/backups/` and kept
for `BACKUP_KEEP_DAYS` days. **Copy that folder off the VPS** as well, for
example once a day and right after the event:

```sh
scp -r root@puntos.example.org:/opt/puntos/deploy/backups ./respaldos-puntos
```

To restore one, replacing what is in the database now:

```sh
docker compose stop api
docker compose exec -T db pg_restore -U pm_owner -d point_management \
  --clean --if-exists --no-owner < backups/puntos-20261127-1500.dump
docker compose up -d     # migrate runs again and restores the API's rights
```

These hourly copies can lose up to an hour of changes if the disk itself
dies. The plan's continuous WAL archiving to another machine, which would
close that gap, is not set up yet; it needs storage outside the VPS.

## 8. Moving data from a development PC

To start the server with data entered elsewhere, such as participants and
the programme:

```sh
# on the PC
pg_dump -U postgres -Fc point_management > inicio.dump
scp inicio.dump root@puntos.example.org:/opt/puntos/deploy/
# on the VPS, then as in "To restore one" above
```
