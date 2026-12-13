<#
.SYNOPSIS
    Runs the FTP/FTPS tests against a real vsftpd in Docker.

.DESCRIPTION
    Builds scripts/ftps-docker (alpine + vsftpd, test CA made at build time),
    starts it on 127.0.0.1 only (21021: explicit FTPS + plain FTP, 21990:
    implicit FTPS, 21100-21119: passive ports), runs
    `cargo test -- --ignored ftps_docker` and always removes the container
    with its volumes. The image is removed too unless -KeepImage is given.

.EXAMPLE
    ./scripts/ftps-docker.ps1
    ./scripts/ftps-docker.ps1 -KeepImage
#>
param([switch]$KeepImage)

$ErrorActionPreference = 'Stop'
$name = 'rift-ftps-test'
$image = 'rift-ftps-test:local'
$root = Split-Path $PSScriptRoot -Parent
$tmp = Join-Path ([IO.Path]::GetTempPath()) "rift-ftps-$PID"

docker version --format '{{.Server.Version}}' | Out-Null
if ($LASTEXITCODE -ne 0) { throw 'Docker is not running.' }

$code = 1
try {
    docker build --pull -q -t $image (Join-Path $PSScriptRoot 'ftps-docker') | Out-Null
    if ($LASTEXITCODE -ne 0) { throw 'docker build failed' }
    docker rm -f -v $name 2>$null | Out-Null
    docker run -d --rm --init --name $name `
        -p 127.0.0.1:21021:21 -p 127.0.0.1:21990:990 `
        -p 127.0.0.1:21100-21119:21100-21119 $image | Out-Null
    if ($LASTEXITCODE -ne 0) { throw 'docker run failed' }

    New-Item -ItemType Directory -Force $tmp | Out-Null
    $ca = Join-Path $tmp 'ca.pem'
    docker cp "${name}:/etc/vsftpd/tls/ca.pem" $ca | Out-Null
    if ($LASTEXITCODE -ne 0) { throw 'could not copy the test CA' }

    # Wait until both control ports answer.
    $deadline = (Get-Date).AddSeconds(20)
    foreach ($port in 21021, 21990) {
        while ($true) {
            $c = [Net.Sockets.TcpClient]::new()
            try { $c.Connect('127.0.0.1', $port); break } catch {
                if ((Get-Date) -gt $deadline) { throw "port $port did not open" }
                Start-Sleep -Milliseconds 200
            } finally { $c.Dispose() }
        }
    }

    $env:RIFT_FTPS_DOCKER_CA = $ca
    Push-Location $root
    try {
        cargo test -- --ignored ftps_docker
        $code = $LASTEXITCODE
    } finally {
        Pop-Location
        Remove-Item Env:RIFT_FTPS_DOCKER_CA -ErrorAction SilentlyContinue
    }
    if ($code -ne 0) {
        Write-Host '--- vsftpd logs ---'
        docker exec $name sh -c 'tail -n 30 /var/log/vsftpd-*.log' 2>&1
    }
} finally {
    docker rm -f -v $name 2>$null | Out-Null
    if (-not $KeepImage) { docker rmi -f $image 2>$null | Out-Null }
    Remove-Item -Recurse -Force $tmp -ErrorAction SilentlyContinue
    $left = docker ps -a --filter "name=$name" --format '{{.Names}}'
    if ($left) { Write-Warning "container still there: $left" }
    else { Write-Host 'Container removed.' }
}
exit $code
