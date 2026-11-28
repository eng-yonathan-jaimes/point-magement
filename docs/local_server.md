# Working on your PC once the server is on the VPS

Written for whoever develops and runs the system, after the event's server
has been set up on the VPS with [deploy/README.md](../deploy/README.md).

From then on there are two servers: **the event's**, on the VPS, and
**yours**, on the development PC. This page covers running yours, choosing
which one each app talks to, bringing the event's data down to try
something on it, and sending a change up.

PC commands are for **PowerShell**, run from the repository folder. Do not
use Git Bash for them: there `cargo` fails with `link: extra operand` (see
[development.md](development.md)). VPS commands run after
`ssh root@puntos.example.org`. Replace `puntos.example.org` with your own
domain everywhere.

## 1. Two servers, nothing shared

| | Your PC | The VPS |
| --- | --- | --- |
| Address | `http://localhost:8080`; from a phone, `http://<PC's IP>:8080` | `https://puntos.example.org` |
| Settings | `.env` in the repository | `/opt/puntos/deploy/.env` |
| Database | PostgreSQL 18 installed on Windows, `point_management` | the `db` container |
| Started with | `cargo run`, in a window you keep open | `docker compose up -d`; starts again by itself after a reboot |
| Admin panel | `http://localhost:5173` (`npm run dev`) | `https://puntos.example.org` |
| Data | for testing; break it freely | the event's real data |

Three rules follow from this:

- **Nothing syncs between them.** Users, participants and points entered in
  one never appear in the other. Moving data is always a deliberate copy:
  VPS to PC in section 4, PC to VPS in deploy/README.md section 8.
- **`CHIP_KEY` and `CHIP_KEY_VERSION` are the same in both settings files.**
  All the passwords differ. The phones are built with that key too
  (`pm.chipKey`), and a phone whose key differs from its server's can read
  no chip.
- **Write the event's shirts with a phone connected to the VPS.** A chip
  holds the participant's code, which is random and made by the database
  the person was added to. A shirt written against your PC's database is
  unknown to the VPS, even for the same person.

## 2. Start the server on your PC

PostgreSQL runs as a Windows service (`postgresql-x64-18`) that starts with
Windows, so it is normally running already. If not, run
`Start-Service postgresql-x64-18` in a PowerShell opened as administrator.

The server takes its settings from the environment only; it does not open
`.env` by itself. Load `.env` into the window first, then start the server:

```powershell
cd "C:\Users\Developer\Documents\software development\point-magement"
Get-Content .env | ForEach-Object { if ($_ -match '^\s*([A-Za-z_][A-Za-z0-9_]*)\s*=\s*(.*?)\s*$') { Set-Item "env:$($Matches[1])" $Matches[2] } }
cargo run --manifest-path crates/server/Cargo.toml
```

When the log says `listening`, open http://localhost:8080/health. It answers
`{"status":"ok","protocol":2}`, where `protocol` is the version in
`crates/core/src/wire.rs`.

That window *is* the server. Keep it open, and press Ctrl+C to stop it.
Settings loaded with `Get-Content` last only in that window, so every new
window needs that line again.

The server applies any new migration in `migrations/` as it starts. After
changing code, press Ctrl+C and run the same `cargo run` again; cargo
rebuilds what changed.

**A fresh database has no users.** Create the first admin before starting
the server, in a window where `.env` is loaded:

```powershell
$env:PM_ADMIN_PASSWORD = 'at-least-8-chars'
cargo run --manifest-path crates/server/Cargo.toml -- create-admin admin
Remove-Item Env:PM_ADMIN_PASSWORD
```

**Tests while the server runs.** Windows locks the running `pm-server.exe`,
so the server's `cargo test` fails with
`failed to remove file … pm-server.exe`. Instead of stopping the server,
build the tests in a folder of their own, from a second window with `.env`
loaded:

```powershell
$env:CARGO_TARGET_DIR = 'crates/server/target/verify'
cargo test --manifest-path crates/server/Cargo.toml
```

That folder takes about 2.5 GB. Check the free space on C: first, and
delete the folder when you need the room back.

## 3. Choose which server each app talks to

### The admin panel in a browser

- **The VPS's panel:** open https://puntos.example.org. It is built into the
  server image, so it is always the version deployed there.
- **Your PC's panel, with your server:**

  ```powershell
  cd apps/web
  npm run dev
  ```

  Open http://localhost:5173. Another device on the same Wi-Fi can open
  `http://<PC's IP>:5173`; the panel finds the server on port 8080 of the
  same address by itself.
- **Your PC's panel with the VPS**, to try a panel change on the real data
  before deploying it:

  ```powershell
  cd apps/web
  $env:VITE_API_URL = 'https://puntos.example.org'
  npm run dev
  ```

  **Everything you do in it changes the event's data.** It works only while
  your code and the VPS have the same protocol version; compare the two
  `/health` answers. To go back, close the window, or run
  `Remove-Item Env:VITE_API_URL` and start `npm run dev` again.

The browser keeps one login per address. When you switch the panel at
`localhost:5173` from one server to the other, expect to log in again.

### The Windows desktop app

- **`npm run dev` in `apps/windows`** opens the panel in a desktop window,
  talking to your PC's server.
- **The installed app** talks only to the server whose address it was built
  with. For the event:

  ```powershell
  cd apps/windows
  $env:VITE_API_URL = 'https://puntos.example.org'
  npx tauri build
  ```

  The installers are written to `target/release/bundle/`. The desktop app
  carries its own copy of the panel from `apps/web`, so a panel change
  reaches desktop users only with a new installer.

### Phones

A phone app is built for one server, set by `pm.serverUrl` in
`apps/android/local.properties`. Build from `apps/android`:

| For | `pm.serverUrl` | Build |
| --- | --- | --- |
| Your PC | `http://192.168.1.42:8080`, using the PC's IPv4 address from `ipconfig` | `.\gradlew.bat assembleDebug` |
| The VPS | `https://puntos.example.org` | `.\gradlew.bat assembleRelease` |

Only debug builds accept a plain `http://` address. A release build refuses
to build without an `https://` one, so an event app cannot end up pointed
at your PC.

Debug and release are the same app signed with different keys, so a phone
holds one or the other, and switching means uninstalling first.
**Uninstalling deletes taps not yet sent.** Before uninstalling, the bar at
the top of the app must say «Al día», not «N por enviar».

The simplest arrangement is one test phone on the debug build with your PC,
and every event phone on the release build with the VPS.

The debug phone must be on the same Wi-Fi as the PC. If the router gives
the PC a new address, put it in `pm.serverUrl` and build again, or reserve
an address for the PC in the router.

## 4. A copy of the event's data on your PC

A copy is useful to reproduce something someone reported, to try a change
on real data, or to rehearse an update. Your server applies the migrations
the VPS has not had yet to the copy as it starts, exactly as the update
will.

**1. Get a backup.** The VPS writes one every hour. Find the newest one and
copy it to the PC:

```powershell
ssh root@puntos.example.org "ls -t /opt/puntos/deploy/backups | head -1"
scp root@puntos.example.org:/opt/puntos/deploy/backups/puntos-20261127-1500.dump $HOME\Downloads\
```

For a backup of this very minute, run this on the VPS first. Named like the
hourly backups, it is deleted with them after `BACKUP_KEEP_DAYS`:

```sh
cd /opt/puntos/deploy
docker compose exec -T db pg_dump -U pm_owner -Fc point_management > backups/puntos-$(date -u +%Y%m%d-%H%M).dump
```

**2. Restore it into a database of its own,** `point_management_vps`, so
your usual test data stays as it is. Use the user from your `DATABASE_URL`
(`postgres` on the development PC); each command asks for its password:

```powershell
$pg = 'C:\Program Files\PostgreSQL\18\bin'
& "$pg\dropdb.exe" -U postgres --if-exists point_management_vps
& "$pg\createdb.exe" -U postgres point_management_vps
& "$pg\pg_restore.exe" -U postgres -d point_management_vps --no-owner --no-privileges "$HOME\Downloads\puntos-20261127-1500.dump"
```

`--no-owner --no-privileges` leave out the VPS's own database roles,
`pm_owner` and `pm_api`, which do not exist on the PC.

**3. Run your server on it.** Stop your usual server first, since both use
port 8080. In a window with `.env` loaded, switch to the copy and start:

```powershell
$env:DATABASE_URL = $env:DATABASE_URL -replace '/point_management$', '/point_management_vps'
cargo run --manifest-path crates/server/Cargo.toml
```

Log in with the VPS's usernames and passwords, which came with the copy.
Real shirts scan too, with the debug phone, since the codes and the key are
the same. To check the points still agree, for instance after a rehearsed
migration:

```powershell
& "$pg\psql.exe" -U postgres -d point_management_vps -c "SELECT * FROM check_invariants();"
```

No rows means the ledger, the totals and the rankings agree.

**4. Clean up.** The copy holds real people's names and the staff's
password hashes. When you are done, delete the `.dump` file and the
database (`& "$pg\dropdb.exe" -U postgres point_management_vps`). Then start
your usual server in a window with `.env` freshly loaded.

## 5. Sending a change to the VPS

### Before

1. Run the tests: both workspaces (see development.md), with the server
   tests built as in section 2 while your server runs. If the panel
   changed, also run `npm run build` in `apps/web`.
2. Try the change by hand on your PC. If it touches points or migrations,
   try it on a copy of the event's data (section 4).
3. Commit it, so you can tell later what the server is running. The update
   script sends the files as they are on the PC; if some are not committed,
   it lists them and asks first.
4. Pick a quiet moment, never during an activity. The VPS builds a new
   image from scratch, which takes ten minutes or more and uses all of its
   processor, slowing the live server down. Then the API and Caddy restart
   for a few seconds. Phones keep their taps and send them once the server
   is back, and open screens reconnect by themselves.

### What needs updating

| You changed | Update |
| --- | --- |
| `crates/server/`, `migrations/` | the VPS |
| `apps/web/` | the VPS, since the panel is built into it, and the Windows installer for desktop users |
| `apps/windows/` | the Windows installer |
| `apps/android/`, `crates/ffi/` | the phones' release app |
| `crates/core/` | the VPS and the phones' release app |
| `PROTOCOL_VERSION` in `crates/core/src/wire.rs` | everything at once: the VPS, the phones' release app and the Windows installer. The server refuses older apps with «Actualice la aplicación» |

### One command

From PowerShell, in the repository folder, with the VPS's address and the
folder the code is in there:

```powershell
.\deploy\update.ps1 -Server root@puntos.example.org -RemoteDir /opt/puntos
```

It copies the code to the VPS, takes a backup there, rebuilds, restarts,
and waits for `/health` to answer. It prints the backup's name: note it, as
it is the one to go back to. `deploy/.env` and `deploy/backups` on the VPS
stay as they are. Without an SSH key set up, it asks for the VPS's password
twice.

If PowerShell refuses to run scripts, start it with
`powershell -ExecutionPolicy Bypass -File .\deploy\update.ps1 -Server …`.

Then open the panel, check the change, and reload any panel tabs that were
already open. Last, build the phone and Windows apps if the table above
says so. The two sections below are the same steps by hand.

### Copying the code to the VPS

If `/opt/puntos` on the VPS is a git clone of a repository you push to,
run `git push` on the PC, then `cd /opt/puntos && git pull` on the VPS.

Without a shared repository, package the commit you have checked out and
copy it over:

```powershell
git archive --format=tar.gz -o "$HOME\Downloads\puntos.tar.gz" HEAD
scp "$HOME\Downloads\puntos.tar.gz" root@puntos.example.org:/tmp/
```

```sh
# on the VPS
tar -xzf /tmp/puntos.tar.gz -C /opt/puntos && rm /tmp/puntos.tar.gz
```

The package holds only committed files, so `deploy/.env` and
`deploy/backups` on the VPS stay as they are. It does not delete files
since removed from the repository; that rarely matters.

### Updating

```sh
# on the VPS
cd /opt/puntos/deploy
docker compose exec -T db pg_dump -U pm_owner -Fc point_management > backups/puntos-$(date -u +%Y%m%d-%H%M).dump
docker compose up -d --build
docker compose ps                 # db, api, web and backup up; migrate exited 0
docker compose logs migrate       # ends with "migrations applied"
curl -s https://puntos.example.org/health
```

The first line is a backup from just before the update: note its name, as
it is the one to go back to. Then open the panel, check the change, and
reload any panel tabs that were already open. Last, build the phone and
Windows apps if the table above says so.

### If it goes wrong

- **`migrate` failed:** `docker compose logs migrate` says why.
  "migration N was previously applied but has been modified" means a
  migration the VPS had already applied was edited. Put that file back as
  it was and make the change in a new, higher-numbered migration.
- **To go back to the previous version,** copy the previous commit up the
  same way (for example `git archive … HEAD~1`) and run
  `docker compose up -d --build`. If the failed update applied a migration,
  the old code refuses that database ("was previously applied but is
  missing"), so restore the backup taken just before the update as well.
  Restore it into an empty database, so nothing the new migration created
  is left behind:

  ```sh
  cd /opt/puntos/deploy
  docker compose stop api backup
  docker compose exec db dropdb -U pm_owner point_management
  docker compose exec db createdb -U pm_owner point_management
  docker compose exec -T db pg_restore -U pm_owner -d point_management --no-owner < backups/puntos-20261127-1500.dump
  docker compose up -d --build
  ```

  Anything entered between the update and the restore is lost.

## 6. When something does not work

- **`DATABASE_URL is not set` or `CHIP_KEY is not set`:** `.env` is not
  loaded in this window. Run the `Get-Content` line from section 2.
- **`could not bind 0.0.0.0:8080`:** a server is already running in another
  window.
- **`failed to remove file … pm-server.exe`:** a test or build ran while the
  server was running. See "Tests while the server runs" in section 2.
- **`link: extra operand`:** cargo was run from Git Bash. Use PowerShell.
- **The debug phone says «Sin conexión»:** check that it is on the same
  Wi-Fi as the PC, and that `pm.serverUrl` still matches the address
  `ipconfig` shows. Then open `http://<PC's IP>:8080/health` in the phone's
  browser. If that does not load, Windows Firewall is blocking it. Mark the
  Wi-Fi as a private network in Windows, then run this in a PowerShell
  opened as administrator:

  ```powershell
  New-NetFirewallRule -DisplayName 'pm-server 8080' -Direction Inbound -Protocol TCP -LocalPort 8080 -Action Allow -Profile Private
  ```

- **A shirt scans on one server but not the other:** it was written against
  the other database (section 1), or the two `CHIP_KEY` values differ.
- **«Actualice la aplicación»:** the app and the server have different
  protocol versions. Compare the two `/health` answers, and build the app
  from the same commit as the server.
