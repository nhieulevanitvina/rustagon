# Windows smoke test (GitHub Actions): install real packages with rgn, start them,
# and check that a PHP page reaches MariaDB, PostgreSQL, Redis and Mailpit.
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
    Write-Host "FAILED: $msg" -ForegroundColor Red
    foreach ($f in "up.log", "up.err", "up2.log", "up2.err") {
        if (Test-Path "$root\$f") { Write-Host "--- $f"; Get-Content "$root\$f" -Tail 40 }
    }
    Get-ChildItem "$root\logs" -ErrorAction SilentlyContinue | ForEach-Object {
        Write-Host "--- $($_.Name)"; Get-Content $_.FullName -Tail 30
    }
    exit 1
}
function WaitHttp($url, $secs) {
    for ($i = 0; $i -lt $secs; $i += 2) {
        try { return (Invoke-WebRequest -UseBasicParsing $url -TimeoutSec 5).Content } catch { Start-Sleep 2 }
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

Step "Nginx + PHP + MariaDB + PostgreSQL + Redis + Mailpit"
$p = Start-Process $rgn -ArgumentList "up", "--for", "240" -PassThru -NoNewWindow -RedirectStandardOutput "$root\up.log" -RedirectStandardError "$root\up.err"
# Start All brings services up one after another (Nginx first, PostgreSQL's first init takes a while):
# poll the page until every service answers, instead of judging the first response
$wanted = "mariadb OK", "pgsql OK", "redis +PONG", "mailpit OK"
$body = $null
for ($i = 0; $i -lt 180; $i += 3) {
    $body = WaitHttp "http://demo.test:8080/" 3
    if ($body -and -not ($wanted | Where-Object { $body -notmatch [regex]::Escape($_) })) { break }
    Start-Sleep 3
}
Get-Content "$root\up.log", "$root\up.err" -ErrorAction SilentlyContinue
if (-not $body) { Fail "http://demo.test:8080 not reachable" }
Write-Host $body
$https = curl.exe -sk https://demo.test:8443/
Write-Host "https: $https"
foreach ($want in $wanted) {
    if ($body -notmatch [regex]::Escape($want)) { Fail "missing '$want'" }
}
if ($https -notmatch "php ") { Fail "HTTPS page" }
& $rgn db mariadb smoke_m; if ($LASTEXITCODE) { Fail "rgn db mariadb" }
& $rgn db postgres smoke_p; if ($LASTEXITCODE) { Fail "rgn db postgres" }
Wait-Process -Id $p.Id -Timeout 300
Write-Host "stopped cleanly"

Step "FrankenPHP (embedded PHP)"
& $rgn install frankenphp
if ($LASTEXITCODE) { Fail "install frankenphp" }
& $rgn web frankenphp
$p = Start-Process $rgn -ArgumentList "up", "web", "--for", "60" -PassThru -NoNewWindow -RedirectStandardOutput "$root\up2.log" -RedirectStandardError "$root\up2.err"
$body = WaitHttp "http://demo.test:8080/" 50
Get-Content "$root\up2.log", "$root\up2.err" -ErrorAction SilentlyContinue
if (-not $body -or $body -notmatch "php ") { Fail "FrankenPHP page" }
Write-Host $body
Wait-Process -Id $p.Id -Timeout 100

Write-Host "`nALL SMOKE TESTS PASSED" -ForegroundColor Green
