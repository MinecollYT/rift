<#
.SYNOPSIS
    Runs the opt-in integration tests against real servers in Docker.

.DESCRIPTION
    Builds and starts scripts/docker-tests/compose.yaml (OpenSSH as server
    and jump host plus a target behind it, vsftpd with plain FTP, explicit
    and implicit FTPS, xrdp), all on 127.0.0.1 only. Then runs
    `cargo test -- --ignored docker_ ftps_docker` (src/docker_tests and the
    vsftpd tests in src/transfer/tests.rs) and always tears everything down:
    containers, networks, volumes and the built images (unless -KeepImages).

    Ports: 22201 sshd, 22203 sshd key-only, 22204 sshd with
    bash, zsh and fish users, 21021 FTP/explicit FTPS,
    21990 implicit FTPS, 21022 FTPS with another certificate, 21100-21129
    passive, 33389 RDP.

.PARAMETER Filter
    Test name filters for cargo (default: docker_ ftps_docker).

.PARAMETER KeepImages
    Keep the built images (faster next run).

.EXAMPLE
    ./scripts/docker-tests.ps1
    ./scripts/docker-tests.ps1 -Filter docker_ssh_ -KeepImages
#>
param(
    [string[]]$Filter = @('docker_', 'ftps_docker'),
    [switch]$KeepImages
)

$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
$compose = Join-Path $PSScriptRoot 'docker-tests\compose.yaml'
$tmp = Join-Path ([IO.Path]::GetTempPath()) "rift-docker-tests-$PID"

docker version --format '{{.Server.Version}}' | Out-Null
if ($LASTEXITCODE -ne 0) { throw 'Docker is not running.' }

function Wait-Port([int]$port, [datetime]$deadline) {
    while ($true) {
        $c = [Net.Sockets.TcpClient]::new()
        try { $c.Connect('127.0.0.1', $port); return } catch {
            if ((Get-Date) -gt $deadline) { throw "port $port did not open" }
            Start-Sleep -Milliseconds 200
        } finally { $c.Dispose() }
    }
}

$code = 1
try {
    docker compose --progress quiet -f $compose up -d --build --quiet-pull 2>&1 | Out-Host
    if ($LASTEXITCODE -ne 0) { throw 'docker compose up failed' }
    $deadline = (Get-Date).AddSeconds(60)
    foreach ($port in 22201, 22203, 22204, 21021, 21990, 21022, 33389) { Wait-Port $port $deadline }

    New-Item -ItemType Directory -Force $tmp | Out-Null
    $ca = Join-Path $tmp 'ca.pem'
    docker cp "rift-docker-tests-ftp-1:/etc/vsftpd/tls/ca.pem" $ca | Out-Null
    if ($LASTEXITCODE -ne 0) { throw 'could not copy the FTP test CA' }

    $env:RIFT_FTPS_DOCKER_CA = $ca
    Push-Location $root
    try {
        cargo test -- --ignored @Filter
        $code = $LASTEXITCODE
    } finally {
        Pop-Location
        Remove-Item Env:RIFT_FTPS_DOCKER_CA -ErrorAction SilentlyContinue
    }
    if ($code -ne 0) {
        Write-Host '--- server logs ---'
        docker compose -f $compose logs --no-color --tail 40 2>&1 | Out-Host
    }
} finally {
    $rmi = if ($KeepImages) { @() } else { @('--rmi', 'all') }
    docker compose -f $compose down -v --remove-orphans @rmi 2>&1 | Out-Null
    Remove-Item -Recurse -Force $tmp -ErrorAction SilentlyContinue
    $left = docker ps -a --filter 'name=rift-docker-tests' --format '{{.Names}}'
    $nets = docker network ls --filter 'name=rift-docker-tests' --format '{{.Name}}'
    if ($left -or $nets) { Write-Warning "still there: $left $nets" }
    else { Write-Host 'Containers, networks and volumes removed.' }
}
exit $code
