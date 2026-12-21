# Windows smoke test (GitHub Actions): install real packages with rgn, start them,
# and check that a PHP page reaches MariaDB, PostgreSQL, Redis and Mailpit; then FrankenPHP,
# a Python app behind the web server, DBeaver and pgAdmin.
# Usage: ci\smoke.ps1 <folder with rgn.exe>
param([string]$bin = "target\release")
$ErrorActionPreference = "Stop"

$root = Join-Path $env:RUNNER_TEMP "rg"
if (-not $env:RUNNER_TEMP) { $root = Join-Path $env:TEMP "rg-smoke" }
Remove-Item -Recurse -Force $root -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force $root | Out-Null
Copy-Item "$bin\rgn.exe", "$bin\rustagon.exe" $root
$env:RUSTAGON_HOME = $root
$rgn = Join-Path $root "rgn.exe"
# ports 80/443 may be taken on CI machines
Set-Content -Encoding ascii "$root\rustagon.toml" "http_port = 8080`r`nhttps_port = 8443`r`n"

function Step($name) { Write-Host "`n===== $name =====" -ForegroundColor Cyan }
function Fail($msg) {
    # logs\ (also uploaded as the smoke-logs artifact) holds up.log/up.err and smoke-result.txt
    Get-ChildItem "$root\logs" -ErrorAction SilentlyContinue | ForEach-Object {
        Write-Host "--- $($_.Name)"; Get-Content $_.FullName -Tail 30
    }
    # last line of the job output = the reason
    Write-Host "`nFAILED: $msg" -ForegroundColor Red
    exit 1
}
function WaitHttp($url, $secs) {
    for ($i = 0; $i -lt $secs; $i += 2) {
        try {
            $c = (Invoke-WebRequest -UseBasicParsing $url -TimeoutSec 20).Content
            # a response without a text Content-Type comes back as bytes
            if ($c -is [byte[]]) { $c = [Text.Encoding]::UTF8.GetString($c) }
            return $c
        } catch { Start-Sleep 2 }
    }
    return $null
}

Step "rgn list"
& $rgn list
if ($LASTEXITCODE) { Fail "rgn list" }

Step "install"
& $rgn install php-8.4 nginx-stable mariadb-11.4 postgresql-17 redis mailpit
if ($LASTEXITCODE) { Fail "rgn install" }

New-Item -ItemType Directory -Force "$root\www\demo\public" | Out-Null
Set-Content -Encoding ascii "$root\www\demo\public\index.php" @'
<?php
echo "php " . PHP_VERSION . "\n";
try { new PDO("mysql:host=127.0.0.1;port=3306", "root", ""); echo "mariadb OK\n"; } catch (Throwable $e) { echo "mariadb FAIL " . $e->getMessage() . "\n"; }
try { new PDO("pgsql:host=127.0.0.1;port=5432;dbname=postgres", "postgres", ""); echo "pgsql OK\n"; } catch (Throwable $e) { echo "pgsql FAIL " . $e->getMessage() . "\n"; }
$r = @fsockopen("127.0.0.1", 6379, $n, $s, 3);
if ($r) { fwrite($r, "PING\r\n"); echo "redis " . trim(fgets($r)) . "\n"; } else { echo "redis FAIL $s\n"; }
$m = @fsockopen("127.0.0.1", 1025, $n, $s, 3);
echo $m ? "mailpit OK\n" : "mailpit FAIL\n";
'@

# Every check runs; all results are collected, written to logs\smoke-result.txt (part of the
# smoke-logs artifact) and summarised at the end - one CI run shows everything that is wrong.
$failures = New-Object System.Collections.Generic.List[string]
$result = Join-Path $root "logs\smoke-result.txt"
function Note($text) { Write-Host $text; Add-Content -Encoding utf8 $result $text }
function Check($ok, $what) {
    if ($ok) { Note "PASS  $what" } else { Note "FAIL  $what"; $failures.Add($what) }
}

Set-Content -Encoding ascii "$root\www\demo\public\v.php" '<?php echo "php " . PHP_VERSION . " " . PHP_SAPI . "\n";'

Step "Nginx + PHP + MariaDB + PostgreSQL + Redis + Mailpit"
New-Item -ItemType Directory -Force "$root\logs" | Out-Null
$p = Start-Process $rgn -ArgumentList "up", "--for", "240" -PassThru -NoNewWindow -RedirectStandardOutput "$root\logs\up.log" -RedirectStandardError "$root\logs\up.err"
# Start All brings services up one after another: poll until every service answers
$wanted = "mariadb OK", "pgsql OK", "redis +PONG", "mailpit OK"
$body = $null
for ($i = 0; $i -lt 180; $i += 3) {
    $body = WaitHttp "http://demo.test:8080/" 3
    if ($body -and -not ($wanted | Where-Object { $body -notmatch [regex]::Escape($_) })) { break }
    Start-Sleep 3
}
Note "--- page (http):`n$body"
Check ($null -ne $body) "web page http://demo.test:8080"
foreach ($want in $wanted) { Check ($body -match [regex]::Escape($want)) "page shows '$want'" }
$https = (curl.exe -sk https://demo.test:8443/ 2>&1) -join "`n"
Note "--- page (https):`n$https"
Check ($https -match "php ") "HTTPS page https://demo.test:8443"
$out = (& $rgn db mariadb smoke_m 2>&1) -join "`n"; $code = $LASTEXITCODE
Note "--- rgn db mariadb (exit $code):`n$out"
Check ($code -eq 0) "rgn db mariadb"
$out = (& $rgn db postgres smoke_p 2>&1) -join "`n"; $code = $LASTEXITCODE
Note "--- rgn db postgres (exit $code):`n$out"
Check ($code -eq 0) "rgn db postgres"
$stopped = $true
try { Wait-Process -Id $p.Id -Timeout 300 -ErrorAction Stop } catch { $stopped = $false; Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue }
Check $stopped "rgn up --for stops by itself"

Step "FrankenPHP (embedded PHP)"
$out = (& $rgn install frankenphp 2>&1) -join "`n"; $code = $LASTEXITCODE
Note "--- rgn install frankenphp (exit $code):`n$out"
Check ($code -eq 0) "install FrankenPHP"
if ($code -eq 0) {
    & $rgn web frankenphp
    $p = Start-Process $rgn -ArgumentList "up", "web", "--for", "60" -PassThru -NoNewWindow -RedirectStandardOutput "$root\logs\up2.log" -RedirectStandardError "$root\logs\up2.err"
    # only the web server runs here: use a page that does not try the (stopped) databases
    $body = WaitHttp "http://demo.test:8080/v.php" 50
    Note "--- FrankenPHP page:`n$body"
    Check ($body -match "php ") "FrankenPHP page"
    try { Wait-Process -Id $p.Id -Timeout 100 -ErrorAction Stop } catch { Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue }
}

Step "Python + uv app behind the web server"
$out = (& $rgn install python uv 2>&1) -join "`n"; $code = $LASTEXITCODE
Note "--- rgn install python uv (exit $code):`n$out"
Check ($code -eq 0) "install Python + uv"
if ($code -eq 0) {
    $ver = (& "$root\bin\shims\python.cmd" --version 2>&1) -join " "
    Note "--- python --version: $ver"
    Check ($ver -match "Python 3\.") "python shim"
    $out = (& $rgn new python pyapp 2>&1) -join "`n"; $code = $LASTEXITCODE
    Note "--- rgn new python pyapp (exit $code):`n$out"
    $app = "$root\www\pyapp"
    Check (($code -eq 0) -and (Test-Path "$app\.venv\Scripts\python.exe")) "Quick App Python (.venv)"
    Push-Location $app
    $out = (& "$root\bin\shims\uv.cmd" pip install six 2>&1) -join "`n"; $code = $LASTEXITCODE
    Pop-Location
    Note "--- uv pip install six (exit $code):`n$out"
    $imp = (& "$app\.venv\Scripts\python.exe" -c "import six; print('six', six.__version__)" 2>&1) -join " "
    Note "--- import six: $imp"
    Check ($imp -match "^six ") "uv pip install + import in .venv"
    Set-Content -Encoding ascii "$app\main.py" @'
import sys, six
from http.server import BaseHTTPRequestHandler, HTTPServer
class H(BaseHTTPRequestHandler):
    def do_GET(self):
        self.send_response(200)
        self.send_header("Content-Type", "text/plain; charset=utf-8")
        self.end_headers()
        self.wfile.write(("py ok %s six %s\n" % (sys.version.split()[0], six.__version__)).encode())
HTTPServer(("127.0.0.1", int(sys.argv[1])), H).serve_forever()
'@
    # {port} is replaced by Rustagon; the venv's python runs the app
    Set-Content -Encoding ascii "$app\.rustagon.toml" 'cmd = ".venv\\Scripts\\python.exe main.py {port}"'
    $p = Start-Process $rgn -ArgumentList "up", "web", "apps", "--for", "90" -PassThru -NoNewWindow -RedirectStandardOutput "$root\logs\up3.log" -RedirectStandardError "$root\logs\up3.err"
    $body = WaitHttp "http://pyapp.test:8080/" 70
    Note "--- Python app page:`n$body"
    Check ($body -match "py ok") "Python app via reverse proxy (http://pyapp.test:8080)"
    try { Wait-Process -Id $p.Id -Timeout 150 -ErrorAction Stop } catch { Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue }
}

Step "DBeaver + pgAdmin (portable)"
$out = (& $rgn install dbeaver 2>&1) -join "`n"; $code = $LASTEXITCODE
Note "--- rgn install dbeaver (exit $code):`n$out"
$dbv = Get-ChildItem "$root\bin\dbeaver" -Recurse -Filter dbeaver.exe -ErrorAction SilentlyContinue | Select-Object -First 1
Check (($code -eq 0) -and $dbv) "install DBeaver (dbeaver.exe)"
$out = (& $rgn install pgadmin 2>&1) -join "`n"; $code = $LASTEXITCODE
Note "--- rgn install pgadmin (exit $code):`n$out"
$pga = Get-ChildItem "$root\bin\pgadmin" -Recurse -Filter pgAdmin4.exe -ErrorAction SilentlyContinue | Select-Object -First 1
$cfg = Get-ChildItem "$root\bin\pgadmin" -Recurse -Filter config_local.py -ErrorAction SilentlyContinue | Select-Object -First 1
# the uninstall entry the silent setup creates must have been removed again
$left = Get-ChildItem 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall' -ErrorAction SilentlyContinue |
    Where-Object { (Get-ItemProperty $_.PSPath -ErrorAction SilentlyContinue).InstallLocation -like "$root\bin\pgadmin\*" }
Note "--- pgAdmin: exe=$($pga.FullName) config=$($cfg.FullName) uninstall-entries-left=$(@($left).Count)"
# third-party installer: reported, but not a failure of Rustagon itself
if (($code -eq 0) -and $pga -and $cfg -and -not $left) { Note "PASS  install pgAdmin (portable + config_local.py, no uninstall entry)" }
else { Note "WARN  install pgAdmin: see output above and logs\pgadmin-setup.log" }

Step "Summary"
Get-Content $result | Select-String "^(PASS|FAIL|WARN)" | ForEach-Object { Write-Host $_ }
if ($failures.Count -gt 0) { Fail ($failures -join "; ") }
Write-Host "`nALL SMOKE TESTS PASSED" -ForegroundColor Green
