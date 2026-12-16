# All checks, run locally before a push. There is no GitHub Actions workflow on
# purpose: Windows runners count double and used up the free minutes.
#
#   scripts/check.ps1          # fmt, clippy, tests
#   scripts/check.ps1 -Audit   # also known vulnerabilities (before a release)
param([switch] $Audit)
$ErrorActionPreference = 'Stop'
Set-Location (Split-Path $PSScriptRoot -Parent)

function Invoke-Check([string[]] $CargoArgs) {
    cargo @CargoArgs
    if ($LASTEXITCODE) { throw "cargo $($CargoArgs -join ' ') failed" }
}

Invoke-Check fmt, --check
Invoke-Check clippy, --all-targets, '--', -D, warnings
Invoke-Check test
if ($Audit) {
    if (-not (Get-Command cargo-audit -ErrorAction SilentlyContinue)) {
        Invoke-Check install, cargo-audit, --locked
    }
    Invoke-Check audit
}
