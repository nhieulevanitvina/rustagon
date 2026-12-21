# Rustagon

A local PHP development environment for **Windows**, written in **Rust**: a Laragon-style app without license pop-ups, with **FrankenPHP** support on top.

![Rustagon](assets/screenshot.png)

- `rustagon.exe` (GUI + system tray icon) and `rgn.exe` (command line)
- Portable like Laragon: everything lives in one folder (e.g. `D:\Rustagon`); copy it to another PC and it still works
- Downloads the **latest components from official sources** (windows.php.net, nginx.org, archive.mariadb.org, GitHub releases...)

## Features

| Laragon | Rustagon |
|---|---|
| Start All / Stop All, tray icon | Yes (the close button hides to the tray) |
| Web server | Nginx (any PHP version via php-cgi) **or FrankenPHP** (Caddy + embedded PHP, worker mode) |
| Switch PHP versions | Any PHP version side by side (4 newest in the quick list, others via *Add your own version*) |
| PHP extensions on/off | Checkboxes in the PHP tab |
| Databases | MariaDB + PostgreSQL (side by side); data folders initialized automatically |
| PostgreSQL, Redis | Yes (enable in Settings) |
| Mail catcher | Mailpit (`php.ini` SMTP points to Mailpit automatically) |
| Auto Virtual Hosts `*.test` | Each folder in `www\` becomes `<name>.test`; `public\` is detected |
| Automatic SSL | Private Root CA + one certificate for every domain, re-issued when sites change |
| Hosts file | Updated automatically (UAC prompt when admin rights are needed) |
| Quick App | Laravel, **Laravel + Filament**, WordPress, Symfony, Go, **Python (blank + .venv)**, Blank (creates DB + vhost) |
| Terminal with tools on PATH | Windows Terminal/cmd with php, composer, go, node, mariadb/psql clients, git |
| Add to system PATH | Through `bin\shims` (php.cmd, composer.cmd...), always pointing at the selected version |
| - | **Go**: toolchain from go.dev + Go apps served at `https://<name>.test` (reverse proxy, auto `go run`) |
| - | **Python**: portable CPython (python-build-standalone) + **uv**; Python apps served at `https://<name>.test` |
| HeidiSQL | Available in Packages, with **DBeaver** and **pgAdmin 4** (all portable); the Database button lists them (and Adminer) |
| Installer | NSIS: VC++ runtime, starter pack download, PATH, shortcuts, start with Windows |
| Quick add (`usr/packages.conf`) | Quick add any version from a URL, local zip or folder (GUI + `rgn add`), remembered in `catalog.toml` |
| Procfile | `[[process]]` in `rustagon.toml` (queue workers, vite, schedulers...) |
| - | Every service has its own config files that Rustagon never overwrites (see below) |
| - | Manual vhosts: turn off auto vhost per folder, write your own (webhosting style) |
| - | Clean machine: Go/Composer/npm caches and global tools kept inside the Rustagon folder |
| - | `rgn` CLI |

## Install

**Installer:** run `Rustagon-Setup-x.y.z.exe`. It installs Rustagon into `C:\Rustagon` (change it to e.g.
`D:\Rustagon`) and the Microsoft Visual C++ Runtime if missing (PHP needs it). Nothing else is
installed by default: the starter pack, Go and *Add to PATH* are optional ticks, and the VC++ Runtime is unticked
when a recent one is already present. Rustagon itself never installs anything you did not pick (no automatic
Composer / CA bundle downloads).

**Portable:** unzip anywhere and run `rustagon.exe`. Make sure the VC++ Runtime is installed:
https://aka.ms/vc14/vc_redist.x64.exe

**Everything is portable.** Every package (PHP, Nginx, FrankenPHP, MariaDB, PostgreSQL, Redis,
Mailpit, Node, Go...) is an official zip extracted into `bin\<kind>\<kind>-<version>`. No Windows services,
no MSI installers, no registry entries; data lives in `data\`. Uninstalling a version just deletes its folder.

First time you use HTTPS: open **Settings > Trust Root CA in Windows** and click *Yes*. Chrome and Edge then
trust `https://*.test`. Firefox does too when `security.enterprise_roots.enabled` is on.

Stop Laragon/XAMPP before you Start, or ports 80/443/3306 will be busy.

## How it works: you decide what runs

1. **Packages tab:** install exactly what you want: a web server (Nginx or FrankenPHP), one or more PHP
   versions, MariaDB and/or PostgreSQL, Redis, Mailpit... Installed versions are listed at the top
   with **Use** (make active) and **Uninstall** (refused while the service is running).
2. **Dashboard:** every installed service gets a row with its version picker, port, Start/Stop/Restart and a
   gear menu with its config files and logs.
   - the web row has a picker for the server type (only installed ones) and a PHP row under it
   - **Auto** = started by *Start All*; untick what you only start by hand
   - MariaDB (3306) and PostgreSQL (5432) can run at the same time
   - a red dot means the service stopped unexpectedly; hover it for the last log lines
3. Services listen on **127.0.0.1 only** (no Windows Firewall prompts). Tick *Settings > Listen on LAN* to reach
   your sites from a phone or another PC.

## Versions & Quick add

Quick lists (Packages tab, or `rgn list`), refreshed from the official sources at start: PHP (4 newest branches),
Nginx stable/mainline, FrankenPHP (3 recent releases, with their embedded PHP), MariaDB 10.11/11.4/11.8, Redis (2 recent), Go and Node.js LTS (2 each), **PostgreSQL 16, 17, 18, 19** (EDB zip binaries, latest patch
release is looked up when you click Install), Redis, Mailpit, Node.js LTS, Go, **Python (2 newest) + uv**, Git,
HeidiSQL, **DBeaver**, **pgAdmin 4**, Composer, Adminer. Quick add also accepts `.tar.gz` archives.
Several versions of the same thing can be installed side by side; pick the active one in the dropdown.

**Add your own version** (like Laragon): Packages > *Add your own version*: choose **what** it is (php, nginx,
mariadb, postgresql...) and a **folder**, a **.zip** or a download URL > *Add*. It is copied to
`bin\<what>\<folder name>` and keeps its own name, e.g. `bin\php\php-8.3.37-Win32-vs16-x64`. Copying a folder into
`bin\<what>\` yourself works too. Command line:

```text
rgn add php D:\Downloads\php-8.3.37-Win32-vs16-x64
rgn add postgresql https://get.enterprisedb.com/postgresql/postgresql-19.0-3-windows-x64-binaries.zip --save
```

New PHP branches (e.g. **PHP 8.6**) are picked up automatically from php.net's release list when Rustagon starts,
so they appear under *Available* without a Rustagon update. PHP 8.6 builds use VS18 and need the latest
Visual C++ Runtime (https://aka.ms/vc14/vc_redist.x64.exe, version 14.50 or newer).

PostgreSQL keeps one data folder per major version (`data\postgresql-17`, `data\postgresql-19`...), because data
files are not compatible between majors. Use `pg_dump` / `pg_upgrade` to move data.

## Configuration: every service has its own files

Rustagon only regenerates files under `etc\<server>\rustagon\` (read-only for you). Everything below is
**yours**: created once with sensible defaults, never overwritten. The gear (config) button on each Dashboard row opens them
(`rgn config <group>` lists them).

| Service | Your files |
|---|---|
| Nginx | `etc\nginx\http.conf` (inside `http {}`), `etc\nginx\sites\*.conf` (your vhosts) |
| FrankenPHP | `etc\frankenphp\global.caddy` (global options), `etc\frankenphp\sites\*.caddy` |
| PHP | `bin\php\<version>\php.ini` (only machine paths are refreshed; add `; rustagon:manual` to stop even that) |
| MariaDB | `etc\mariadb\my.ini` (port/datadir/basedir come from Rustagon; data in `data\mariadb`) |
| PostgreSQL | `data\postgresql-<major>\postgresql.conf`, `pg_hba.conf` |
| Redis | `etc\redis\redis.conf` (port/dir come from Rustagon) |
| Go / app sites | `www\<site>\.rustagon.toml` |
| Everything else | `rustagon.toml` |

`rustagon.toml` extras:

```toml
[env]                         # extra environment for all services, apps, processes and the Terminal
APP_ENV = "local"

[extra_args]                  # extra command-line arguments per service
redis   = ["--maxmemory", "512mb"]
mailpit = ["--max", "5000"]
# keys: web, php-cgi, mariadb, postgres, redis, mailpit

[[process]]                   # background processes, shown as "Processes" on the Dashboard
name = "queue"
cmd  = "php artisan queue:work"
cwd  = "www/erp"              # relative to the Rustagon folder, or absolute

[[process]]
name = "vite"
cmd  = "npm run dev"
cwd  = "www/erp"
autostart = true
```

After editing `rustagon.toml` by hand click **Reload** (or Settings > Reload rustagon.toml).

## Your own virtual hosts (webhosting style)

Auto vhosts are optional per folder. For a folder you want to manage yourself, e.g. `www\hosting\`:

1. Create `www\hosting\.rustagon.toml` (the gear button in the Sites tab creates a template):
   ```toml
   auto    = false                                   # Rustagon does not generate a vhost for this folder
   domains = ["myshop.local", "www.myshop.local"]    # added to the hosts file and the SSL certificate
   ```
2. Write your vhost in `etc\nginx\sites\myshop.conf` (or `etc\frankenphp\sites\*.caddy`).
   Use `fastcgi_pass php_upstream;` for PHP with Nginx; the certificate is `etc\ssl\rustagon.crt` / `rustagon.key`.
3. Click **Reload**.

Shortcut: the scissors (eject) button in the Sites tab (or `rgn eject <site>`) copies the generated vhost of a site into your
`sites\` folder and switches that folder to `auto = false`, so you start from a working config.

Domains that do not belong to any www folder: Settings > *Extra domains* (hosts file + SSL only).
Folders whose name starts with `_` or `.` are ignored completely.

## Clean machine

Everything lives in the Rustagon folder. With **Settings > Clean machine** (on by default) Rustagon also points
tool caches and global installs into it for services, apps, Quick App and the Terminal:

| Tool | Where |
|---|---|
| Go | `GOPATH=data\go`, `GOMODCACHE=data\go\pkg\mod`, `GOCACHE=tmp\go-build`, `GOENV=etc\go\env` |
| Composer | `COMPOSER_HOME=data\composer`, `COMPOSER_CACHE_DIR=tmp\composer-cache` |
| npm / yarn | `npm_config_cache=tmp\npm-cache`, `npm_config_prefix=data\npm` (global installs), `YARN_CACHE_FOLDER` |
| Python / pip | `PIP_CACHE_DIR=tmp\pip-cache`, `PYTHONUSERBASE=data\python` (`pip install --user`) |
| uv | `UV_CACHE_DIR=tmp\uv-cache`, `UV_TOOL_DIR=data\uv\tools`, `UV_TOOL_BIN_DIR=data\uv\bin`; uses Rustagon's Python only (`UV_PYTHON_PREFERENCE=only-system`, `UV_PYTHON_DOWNLOADS=never`) |
| DBeaver / pgAdmin | workspace `data\dbeaver` (when opened from Rustagon), `data\pgadmin` (`config_local.py`) |

What still touches Windows, and how to avoid it:
- **hosts file**: needed for `*.test` (only a marked block is edited; it is removed when there are no sites)
- **Root CA** in your user certificate store: only if you click *Trust Root CA* (remove it with `certmgr.msc`)
- **User PATH**: only if you tick it in the installer / click *Add to PATH*. Skip it and use the Terminal button
- **Start with Windows**: only if enabled
- **Visual C++ Runtime**: system-wide, required by PHP
- Installer: an uninstall entry in Apps & Features. For zero registry use the portable zip instead

Install to `D:\Rustagon` by changing the folder in the installer (or unzip the portable build there).

## Build

### On Windows
```powershell
winget install Microsoft.VisualStudio.2022.BuildTools --override "--quiet --wait --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"
winget install Rustlang.Rustup
winget install NSIS.NSIS
# reopen PowerShell, then:
Set-ExecutionPolicy -Scope Process Bypass
.\build.ps1      # -> dist\Rustagon-Setup-0.1.0.exe + dist\Rustagon-0.1.0-portable.zip
```

### With GitHub Actions
Push the repo to GitHub. `.github/workflows/build.yml` builds on `windows-latest` and uploads the installer as a build artifact (Actions > run > Summary > Artifacts). Pushing a tag such as `v0.1.0` also creates a GitHub Release.

## Everyday use

- **New site:** create `C:\Rustagon\www\erp`, click **Reload**, open `https://erp.test`
- **Quick App:** go to the Sites tab, pick *Laravel + Filament*, type `erp`, click **Create**. Rustagon runs composer, creates database `erp`, edits `.env`, runs migrations, and sets up the vhost and SSL
- **Switch PHP:** pick a version in the PHP dropdown, then click **Reload**
- **Switch web server:** Dashboard > web row > Nginx / FrankenPHP
- **Custom config:** `etc\nginx\sites\*.conf`, `etc\frankenphp\sites\*.caddy` (see Configuration)

### `rgn` CLI
```text
rgn list                        # catalog + installed versions
rgn install php-8.3 frankenphp go redis nodejs-lts heidisql git
rgn add postgresql 19.0 <url-or-zip-or-folder> --save   # Quick add
rgn remove php php-8.3.29       # uninstall a version
rgn use php php-8.3.29          # select the active version
rgn web nginx|frankenphp       # choose the web server
rgn auto redis on|off           # include a service in Start All
rgn up                          # Start All in the foreground (Ctrl+C stops everything)
rgn up web mariadb postgres     # only some services
rgn db mariadb shop             # create a database (or: postgres)
rgn new filament erp --db postgres   # Quick App (db: auto, mariadb, postgres, none)
rgn new go hello                # Go app -> https://hello.test
rgn new python api              # Python project with .venv (set cmd in .rustagon.toml)
rgn open dbeaver                # heidisql | dbeaver | pgadmin
rgn hosts-grant                 # one UAC prompt, then no more prompts when the hosts file changes
rgn ext on redis                # enable a PHP extension
rgn status | rgn sync | rgn config web | rgn eject <site> | rgn trust-ca | rgn path-add
```

## FrankenPHP

FrankenPHP runs natively on Windows since v1.12 (release zip `frankenphp-windows-x86_64.zip`). PHP is compiled
into `frankenphp.exe`, so **each FrankenPHP release comes with one PHP version** (shown on the Dashboard, e.g.
"PHP 8.6.0 (built into FrankenPHP)"; the Packages list shows it per release when the release notes say).
For another embedded PHP version install another FrankenPHP release; for any other PHP version use Nginx.

For **worker mode** (Laravel Octane, Symfony Runtime) add your own site in `etc\frankenphp\custom\octane.caddy`:
```caddy
http://octane.test:80 {
	root * "C:/Rustagon/www/erp/public"
	php_server {
		worker "C:/Rustagon/www/erp/public/frankenphp-worker.php"
	}
}
```

## Go

Install **Go** from the Packages tab (or `rgn install go`, or the installer option). `go` and `gofmt` are then on the Terminal PATH and in `bin\shims`.

**Go apps as sites:** a folder in `www\` that has a `go.mod` (and no `index.php`) is a Go app:
- Rustagon runs `go run .` in that folder (the **Apps (Go)** row on the Dashboard; Start All includes it)
- the app gets its port in the `PORT` environment variable (8100, 8101, ... ; first port is in Settings)
- `https://<name>.test` is reverse-proxied to it by Nginx / FrankenPHP, with SSL and WebSockets
- output goes to `logs\app-<name>.log` (the log button in the Sites tab)

Your app must listen on `PORT`:
```go
port := os.Getenv("PORT")
http.ListenAndServe("127.0.0.1:"+port, mux)
```
Quick App > **Go (net/http)** (or `rgn new go hello`) creates a ready-to-run example. **Reload** restarts apps so code changes are picked up.

**Custom command / fixed port:** add `www\<site>\.rustagon.toml`:
```toml
cmd  = "air"     # hot reload (go install github.com/air-verse/air@latest)
port = 8200      # fixed port instead of the automatic one
```
The same file works for any other app server (e.g. `cmd = "npm run start"` for Node), and `root = "dist"` sets a custom document root for PHP/static sites.

## Python

Install **Python** (2 newest versions in the quick list; complete builds from
[python-build-standalone](https://github.com/astral-sh/python-build-standalone): pip, venv, tkinter) and **uv**
from the Packages tab (`rgn install python uv`). `python`, `pythonw`, `pip`, `uv`, `uvx` are in `bin\shims`
and on the Terminal PATH; the active version is chosen in the Dashboard's *Runtimes* row.

**Python apps as sites:** Quick App > **Python (blank + .venv)** (or `rgn new python api`) creates
`www\api\` with a `.venv` (made by `uv venv` with Rustagon's Python) and a `.rustagon.toml` with example
commands. Install your framework and uncomment one `cmd`:
```text
cd www\api
uv pip install fastapi uvicorn
```
```toml
cmd = "uv run uvicorn main:app --reload --port {port}"
```
Rustagon runs the command (`{port}` is replaced, `PORT` is also set), and `https://api.test` is proxied to it
by Nginx / FrankenPHP, exactly like Go apps. Logs: `logs\app-api.log`.

**Frappe / ERPNext** need Linux (bench is Unix-only): run them in WSL2, not in Rustagon.

## Database GUIs

| Tool | Notes |
|---|---|
| HeidiSQL | MariaDB + PostgreSQL (Rustagon copies `libpq.dll` next to it) |
| DBeaver CE | Official zip with Java included; opened with `-data data\dbeaver` |
| pgAdmin 4 | No portable zip exists: Rustagon runs the official installer **silently in per-user mode** (no admin rights) straight into `bin\pgadmin\<version>`, then removes its uninstall entry, shortcuts and uninstaller, and writes `config_local.py` so its data stays in `data\pgadmin`. Delete it from the Packages tab like any other package |
| Adminer | In the browser: `http://localhost/adminer/` |

The Dashboard's **Database** button opens the only installed tool, or shows a menu when there are several.

## Laravel / Filament

Quick App (Sites tab or `rgn new laravel|filament <name> --db postgres|mariadb`) creates the project, the database
and the vhost, and fills `.env`:
- `DB_*` for the chosen database (PostgreSQL user `postgres`, MariaDB user `root`, no password)
- Mailpit installed: `MAIL_*` point to it (http://localhost:8025 shows the mails)
- Redis installed: `composer require predis/predis`, `REDIS_CLIENT=predis`, and cache, sessions and queues on Redis.
  predis is a pure-PHP client, so it works with every PHP version (the phpredis DLL is not needed).

OPcache is on by default (tab PHP has a switch); code changes are still picked up immediately.

## Recommended extras

1. **Microsoft Visual C++ Runtime x64**: required by PHP. The installer handles it.
2. **Exclude `C:\Rustagon` from Windows Defender**. This makes composer, npm and PHP much faster:
   `Add-MpPreference -ExclusionPath "C:\Rustagon"` (admin PowerShell)
3. **Git for Windows** (or MinGit from the Packages tab)
4. **Node.js LTS** (Packages tab) for Vite/Tailwind in Laravel/Filament
5. **Windows Terminal**: the Terminal button uses it when present
6. **HeidiSQL, DBeaver or pgAdmin** for databases (all in the Packages tab). For PostgreSQL, HeidiSQL needs
   `libpq.dll` in its folder: Rustagon copies it from your installed PostgreSQL automatically; then pick
   **libpq.dll** in HeidiSQL's *Library* drop-down.
7. **Xdebug**: download the matching `php_xdebug.dll` (NTS, x64) from xdebug.org, copy it to `bin\php\<version>\ext\`, then add `zend_extension=xdebug` and `xdebug.mode=debug` to php.ini

## Folder layout

```text
C:\Rustagon\
  rustagon.exe  rgn.exe  rustagon.toml (settings)  catalog.toml (package catalog)
  bin\php\php-8.4.x\  bin\nginx\nginx-1.x\  bin\go\go-1.x\  bin\python\python-3.x\  bin\uv\
  bin\dbeaver\  bin\pgadmin\  bin\mariadb\...  bin\shims\
  etc\nginx|frankenphp|mariadb|redis|ssl|apps\   <- generated
  www\                                           <- your projects
  data\mariadb|postgresql-<major>|redis|mailpit\   <- data
  logs\  tmp\
```

## Known limitations

- Subdomains like `api.erp.test` are already in the web server config and the SSL certificate, but the hosts file cannot do wildcards. Add them to *Extra domains* or a site's `domains` list (or use Acrylic DNS).
- No site sharing (ngrok/cloudflared), no Memcached/MongoDB, and no per-site PHP version yet. All sites share the PHP version selected for the web server.
- A version missing from the quick lists: download it and add it with *Add your own version* (Packages).

MIT License.
