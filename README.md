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
| Apache / Nginx | Apache (Apache Lounge) / Nginx, **plus FrankenPHP** (Caddy + embedded PHP, worker mode) |
| Switch PHP versions | PHP 8.1 - 8.5 (NTS x64), several versions side by side |
| PHP extensions on/off | Checkboxes in the PHP tab |
| MySQL / MariaDB | Data folder initialized automatically, user `root` with empty password (configurable) |
| PostgreSQL, Redis | Yes (enable in Settings) |
| Mail catcher | Mailpit (`php.ini` SMTP points to Mailpit automatically) |
| Auto Virtual Hosts `*.test` | Each folder in `www\` becomes `<name>.test`; `public\` is detected |
| Automatic SSL | Private Root CA + one certificate for every domain, re-issued when sites change |
| Hosts file | Updated automatically (UAC prompt when admin rights are needed) |
| Quick App | Laravel, **Laravel + Filament**, WordPress, Symfony, Blank (creates DB + vhost) |
| Terminal with tools on PATH | Windows Terminal/cmd with php, composer, node, mysql, git |
| Add to system PATH | Through `bin\shims` (php.cmd, composer.cmd...), always pointing at the selected version |
| - | **Go**: toolchain from go.dev + Go apps served at `https://<name>.test` (reverse proxy, auto `go run`) |
| HeidiSQL | Available in Packages; the Database button opens Adminer when HeidiSQL is missing |
| Installer | NSIS: VC++ runtime, starter pack download, PATH, shortcuts, start with Windows |
| Quick add (`usr/packages.conf`) | Quick add any version from a URL, local zip or folder (GUI + `rgn add`), remembered in `catalog.toml` |
| Procfile | `[[process]]` in `rustagon.toml` (queue workers, vite, schedulers...) |
| - | Every service has its own config files that Rustagon never overwrites (see below) |
| - | Manual vhosts: turn off auto vhost per folder, write your own (webhosting style) |
| - | Clean machine: Go/Composer/npm caches and global tools kept inside the Rustagon folder |
| - | `rgn` CLI |

## Install

**Installer:** run `Rustagon-Setup-x.y.z.exe`. It installs Rustagon into `C:\Rustagon` (change it to e.g.
`D:\Rustagon`) and the Microsoft Visual C++ Runtime if missing (PHP and Apache need it). Nothing else is
installed by default: the starter pack, Go and *Add to PATH* are optional ticks.

**Portable:** unzip anywhere and run `rustagon.exe`. Make sure the VC++ Runtime is installed:
https://aka.ms/vc14/vc_redist.x64.exe

**Everything is portable.** Every package (PHP, Nginx, Apache, FrankenPHP, MariaDB, MySQL, PostgreSQL, Redis,
Mailpit, Node, Go...) is an official zip extracted into `bin\<kind>\<kind>-<version>`. No Windows services,
no MSI installers, no registry entries; data lives in `data\`. Uninstalling a version just deletes its folder.

First time you use HTTPS: open **Settings > Trust Root CA in Windows** and click *Yes*. Chrome and Edge then
trust `https://*.test`. Firefox does too when `security.enterprise_roots.enabled` is on.

Stop Laragon/XAMPP before you Start, or ports 80/443/3306 will be busy.

## How it works: you decide what runs

1. **Packages tab:** install exactly what you want: a web server (Nginx, Apache or FrankenPHP), one or more PHP
   versions, MariaDB and/or MySQL and/or PostgreSQL, Redis, Mailpit... Installed versions are listed at the top
   with **Use** (make active) and **Uninstall** (refused while the service is running).
2. **Dashboard:** every installed service gets a row with its version picker, port, Start/Stop/Restart and a
   gear menu with its config files and logs.
   - the web row has a picker for the server type (only installed ones) and a PHP row under it
   - **Auto** = started by *Start All*; untick what you only start by hand
   - MariaDB (3306), MySQL (3307) and PostgreSQL (5432) can all run at the same time
   - a red dot means the service stopped unexpectedly; hover it for the last log lines
3. Services listen on **127.0.0.1 only** (no Windows Firewall prompts). Tick *Settings > Listen on LAN* to reach
   your sites from a phone or another PC.

## Versions & Quick add

Built-in packages (Packages tab, or `rgn list`): PHP 8.1-8.5, Nginx stable/mainline, Apache, FrankenPHP,
MariaDB 10.11/11.4/11.8, MySQL 8.0/8.4, **PostgreSQL 14, 15, 16, 17, 18, 19** (EDB zip binaries, latest patch
release is looked up when you click Install), Redis, Mailpit, Node.js LTS, Go, Git, HeidiSQL, Composer, Adminer.
Several versions of the same thing can be installed side by side; pick the active one in the dropdown.

**Quick add** (like Laragon's *Quick add*): Packages > Quick add, or

```text
rgn add postgresql 19.0 https://get.enterprisedb.com/postgresql/postgresql-19.0-3-windows-x64-binaries.zip --save
rgn add php 7.4.33 https://windows.php.net/downloads/releases/archives/php-7.4.33-nts-Win32-vc15-x64.zip --save
rgn add mysql 9.5.0 D:\Downloads\mysql-9.5.0-winx64.zip
rgn add nodejs 20.18.0 D:\portable\node-v20.18.0-win-x64        # a folder works too
```

It installs into `bin\<kind>\<kind>-<version>`; `--save` remembers the URL in `catalog.toml` so it shows up in
the Packages list. You can also just copy a folder into `bin\<kind>\` yourself. Any other kind you add
(e.g. `bin\deno\deno-2.1\`) is put on the Terminal PATH automatically.

PostgreSQL keeps one data folder per major version (`data\postgresql-17`, `data\postgresql-19`...), because data
files are not compatible between majors. Use `pg_dump` / `pg_upgrade` to move data.

## Configuration: every service has its own files

Rustagon only regenerates files under `etc\<server>\rustagon\` (read-only for you). Everything below is
**yours**: created once with sensible defaults, never overwritten. The gear (config) button on each Dashboard row opens them
(`rgn config <group>` lists them).

| Service | Your files |
|---|---|
| Nginx | `etc\nginx\http.conf` (inside `http {}`), `etc\nginx\sites\*.conf` (your vhosts) |
| Apache | `etc\apache\httpd.conf` (global settings, extra modules), `etc\apache\sites\*.conf` |
| FrankenPHP | `etc\frankenphp\global.caddy` (global options), `etc\frankenphp\sites\*.caddy` |
| PHP | `bin\php\<version>\php.ini` (only machine paths are refreshed; add `; rustagon:manual` to stop even that) |
| MariaDB / MySQL | `etc\mariadb\my.ini` / `etc\mysql\my.ini` (port/datadir/basedir come from Rustagon; data in `data\mariadb`, `data\mysql`) |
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
# keys: web, php-cgi, mariadb, mysql, postgres, redis, mailpit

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
2. Write your vhost in `etc\nginx\sites\myshop.conf` (or `etc\apache\sites\`, `etc\frankenphp\sites\`).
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

What still touches Windows, and how to avoid it:
- **hosts file**: needed for `*.test` (only a marked block is edited; it is removed when there are no sites)
- **Root CA** in your user certificate store: only if you click *Trust Root CA* (remove it with `certmgr.msc`)
- **User PATH**: only if you tick it in the installer / click *Add to PATH*. Skip it and use the Terminal button
- **Start with Windows**: only if enabled
- **Visual C++ Runtime**: system-wide, required by PHP/Apache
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
- **Switch web server:** Settings > Nginx / Apache / FrankenPHP > Save > Start
- **Custom config:** `etc\nginx\custom\*.conf`, `etc\apache\custom\*.conf`, `etc\frankenphp\custom\*.caddy` (generated files are overwritten)

### `rgn` CLI
```text
rgn list                        # catalog + installed versions
rgn install php-8.3 frankenphp go redis nodejs-lts heidisql git
rgn add postgresql 19.0 <url-or-zip-or-folder> --save   # Quick add
rgn remove php php-8.3.29       # uninstall a version
rgn use php php-8.3.29          # select the active version
rgn web nginx|apache|frankenphp # choose the web server
rgn auto mysql on|off           # include a service in Start All
rgn up                          # Start All in the foreground (Ctrl+C stops everything)
rgn up web mariadb postgres     # only some services
rgn db mariadb shop             # create a database (also: mysql, postgres)
rgn new filament erp --db postgres   # Quick App (db: auto, mariadb, mysql, postgres, none)
rgn new go hello                # Go app -> https://hello.test
rgn ext on redis                # enable a PHP extension
rgn status | rgn sync | rgn config web | rgn eject <site> | rgn trust-ca | rgn path-add
```

## FrankenPHP

FrankenPHP runs natively on Windows since v1.12 and ships its own PHP (the release zip
`frankenphp-windows-x86_64.zip`), so no php-cgi is needed and the PHP row disappears when it is the web server. Rustagon writes `etc\frankenphp\Caddyfile` with `php_server` for each site; its `php.ini` lives in the FrankenPHP folder (open it from the PHP tab).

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
- `https://<name>.test` is reverse-proxied to it by Nginx / Apache / FrankenPHP, with SSL and WebSockets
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

## Recommended extras

1. **Microsoft Visual C++ Runtime x64**: required by PHP and Apache. The installer handles it.
2. **Exclude `C:\Rustagon` from Windows Defender**. This makes composer, npm and PHP much faster:
   `Add-MpPreference -ExclusionPath "C:\Rustagon"` (admin PowerShell)
3. **Git for Windows** (or MinGit from the Packages tab)
4. **Node.js LTS** (Packages tab) for Vite/Tailwind in Laravel/Filament
5. **Windows Terminal**: the Terminal button uses it when present
6. **HeidiSQL or DBeaver** for databases (HeidiSQL is in the Packages tab)
7. **Xdebug**: download the matching `php_xdebug.dll` (NTS, x64) from xdebug.org, copy it to `bin\php\<version>\ext\`, then add `zend_extension=xdebug` and `xdebug.mode=debug` to php.ini

## Folder layout

```text
C:\Rustagon\
  rustagon.exe  rgn.exe  rustagon.toml (settings)  catalog.toml (package catalog)
  bin\php\php-8.4.x\  bin\nginx\nginx-1.x\  bin\go\go-1.x\  bin\mariadb\...  bin\shims\
  etc\nginx|apache|frankenphp|mariadb|ssl|apps\   <- generated
  www\                                           <- your projects
  data\mariadb|mysql|postgresql|redis|mailpit\   <- data
  logs\  tmp\
```

## Known limitations

- Subdomains like `api.erp.test` are already in the web server config and the SSL certificate, but the hosts file cannot do wildcards. Add them to *Extra domains* or a site's `domains` list (or use Acrylic DNS).
- No site sharing (ngrok/cloudflared), no Memcached/MongoDB, and no per-site PHP version yet. All sites share the PHP version selected for the web server.
- Built-in download URLs can go stale (MySQL is pinned to specific versions). If one fails, use Quick add with a current URL.

MIT License.
