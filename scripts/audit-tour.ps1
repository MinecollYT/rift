# Dev-only screenshot tour: builds Rift with the `audit-tour` feature and
# walks through its views with a demo profile, saving one PNG per view.
#
#   scripts/audit-tour.ps1 -Out C:\shots -Lang de -Theme dark
#   scripts/audit-tour.ps1 -Out C:\shots -Lang en -Theme light -Only 10_,20_
#   scripts/audit-tour.ps1 -Out C:\shots -Readme   # README images instead
#
# -Readme also starts examples/demo_server (fake hosts on 127.0.0.2 to
# 127.0.0.5 port 22) and takes the README scenes (src/ui/app/tour/readme.rs).
#
# Never touches the real config: Rift runs from a copied exe in portable mode
# (config next to the exe) with USERPROFILE pointed at a temporary home, so
# ~/.ssh (known_hosts, config, keys) is fake too. Local test servers: two
# echo SSH servers (2222, 2223 with a changed host key) and an FTP server
# (2121). Everything temporary is removed at the end.
param(
    [Parameter(Mandatory)] [string] $Out,
    # A code from src/i18n.rs (en, de, pt-BR, zh-CN, ...), which is also the name of its locale file.
    [ValidateScript({ Test-Path (Join-Path $PSScriptRoot "..\locales\$_.yml") })] [string] $Lang = 'en',
    [ValidateSet('dark', 'light')] [string] $Theme = 'dark',
    [string] $Only = '',
    [string] $TargetDir = $(if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $PSScriptRoot '..\target' }),
    [switch] $NoBuild,
    [switch] $Readme
)
$ErrorActionPreference = 'Stop'
$repo = Resolve-Path (Join-Path $PSScriptRoot '..')
# The spelling of the file name: "pt-br" is no valid setting.
$Lang = (Get-ChildItem "$repo\locales" -Filter "$Lang.yml").BaseName
$env:CARGO_TARGET_DIR = $TargetDir
if (-not $NoBuild) {
    cargo build --features audit-tour --manifest-path "$repo\Cargo.toml"
    if ($LASTEXITCODE) { throw 'build failed' }
    cargo build --example echo_server --example audit_ftp --example demo_server --manifest-path "$repo\Cargo.toml"
    if ($LASTEXITCODE) { throw 'example build failed' }
}
$bin = Join-Path $TargetDir 'debug'

# README mode: under C:\Users\Public, so paths in the images (key files)
# carry no user name.
$base = if ($Readme) { $env:PUBLIC } else { [IO.Path]::GetTempPath() }
$root = Join-Path $base ($(if ($Readme) { 'rift-demo-' } else { 'rift-audit-' }) + [guid]::NewGuid().ToString('N').Substring(0, 8))
$app = New-Item -ItemType Directory -Force (Join-Path $root 'app')
$home_ = New-Item -ItemType Directory -Force (Join-Path $root 'home')
$ssh = New-Item -ItemType Directory -Force (Join-Path $home_ '.ssh')
$fx = New-Item -ItemType Directory -Force (Join-Path $root 'fixtures')
$ftpRoot = New-Item -ItemType Directory -Force (Join-Path $root 'ftp')
New-Item -ItemType Directory -Force $Out | Out-Null
$procs = @()
try {
    # Portable Rift with a fixed look.
    Copy-Item (Join-Path $bin 'rift.exe') $app
    New-Item -ItemType File (Join-Path $app 'rift.portable') | Out-Null
    @"
version = 1
active_profile = "default"

[settings]
language = "$Lang"
theme = "$Theme"
backdrop = "solid"
check_updates = false
"@ | Set-Content -Encoding utf8NoBOM (Join-Path $app 'config.toml')

    # Fake ~/.ssh: keys for the key manager, a config to import, and a
    # known_hosts entry that does not match the echo server on 2223.
    Copy-Item "$repo\testdata\keys\ed25519_plain" (Join-Path $ssh 'id_ed25519')
    Copy-Item "$repo\testdata\keys\ed25519_encrypted" (Join-Path $ssh 'id_ed25519_work')
    Copy-Item "$repo\testdata\keys\ed25519_encrypted.pub" (Join-Path $ssh 'id_ed25519_work.pub')
    Copy-Item "$repo\testdata\keys\rsa_pkcs1.pem" (Join-Path $ssh 'id_rsa_legacy')
    Copy-Item "$repo\testdata\keys\ppk\id_ed25519.ppk" (Join-Path $ssh 'putty_key.ppk')
    $other = (Get-Content "$repo\testdata\keys\ppk\id_ed25519.pub" -Raw).Trim().Split(' ')
    "[127.0.0.1]:2223 $($other[0]) $($other[1])" | Set-Content -Encoding ascii (Join-Path $ssh 'known_hosts')
    @"
Host bastion
    HostName bastion.example.com
    User deploy
    IdentityFile ~/.ssh/id_ed25519

Host web-*
    User www

Host web-01
    HostName 192.0.2.11
    ProxyJump bastion

Host db
    HostName 192.0.2.10
    Port 2222
    User postgres
    LocalForward 15432 127.0.0.1:5432
"@ | Set-Content -Encoding utf8NoBOM (Join-Path $ssh 'config')

    # Import fixtures (same shapes as the unit tests).
    $mobaSsh = { param($h, $p, $u) " #109#0%$h%$p%$u%%-1%-1%%%%%0%0%0%%%-1%0%0%0%%1080%%0%0%1%%0%%%0%-1%-1%0#MobaFont%10%0%0%-1%15%236,236,236%30,30,30%180,180,180%0%-1%0%%xterm%-1%-1%_Std_Colors_0_%80%24%0%1%-1%<none>%%0%0%-1#0# #-1" }
    @"
[Bookmarks]
SubRep=
ImgNum=42
web=$(& $mobaSsh 'web.example.com' '22' 'alice')
desk= #91#4%win.example.com%3390%EXAMPLE\bob%%-1%%%%%0%0%%%%%%%%%%0#MobaFont#0# #-1
files= #130#6%ftp.example.com%%anon%%#MobaFont#0# #-1
vnc= #128#5%192.0.2.9%5900#MobaFont#0# #-1
[Bookmarks_1]
SubRep=Work\Lab
ImgNum=41
lab=$(& $mobaSsh 'lab.example.com' '2200' '')
"@ | Set-Content -Encoding utf8NoBOM (Join-Path $fx 'MobaXterm.ini')
    @"
[Sessions\Default%20Settings]
HostName=
[Sessions\Customers/acme/web]
HostName=web.acme.example.com
PortNumber=2022
UserName=bob
FSProtocol=2
[Sessions\Customers/acme/ftp]
HostName=ftp.acme.example.com
UserName=upload
FSProtocol=5
Ftps=1
[Sessions\scp-only]
HostName=192.0.2.60
FSProtocol=0
"@ | Set-Content -Encoding utf8NoBOM (Join-Path $fx 'WinSCP.ini')
    $xp = Join-Path $fx 'xpipe'
    function XStore($uuid, $entry, $store) {
        $d = New-Item -ItemType Directory -Force (Join-Path $xp "stores\$uuid")
        $entry.uuid = $uuid
        $entry | ConvertTo-Json -Compress -Depth 8 | Set-Content -Encoding utf8NoBOM (Join-Path $d 'entry.json')
        $store | ConvertTo-Json -Compress -Depth 8 | Set-Content -Encoding utf8NoBOM (Join-Path $d 'store.json')
    }
    function XCat($uuid, $name, $parent) {
        $d = New-Item -ItemType Directory -Force (Join-Path $xp "categories\$uuid")
        @{ uuid = $uuid; name = $name; parentUuid = $parent; share = $false } | ConvertTo-Json -Compress | Set-Content -Encoding utf8NoBOM (Join-Path $d 'category.json')
    }
    $all = 'bfb0b51a-e7a3-4ce4-8878-8d4cb5828d6c'; $def = '97458c07-75c0-4f9d-a06e-92d8cdf67c40'; $local = 'f0ec68aa-63f5-405c-b178-9a4454556d6b'
    $work = '00000000-0000-4000-8000-000000000002'; $ident = '00000000-0000-4000-8000-000000000001'
    XCat $all 'All connections' $null; XCat $def 'Default' $all; XCat $work 'Work' $all
    XStore $local @{ name = 'Local Machine' } @{ type = 'local' }
    XStore $ident @{ name = 'me' } @{ type = 'localIdentity'; username = 'alice' }
    $sshStore = { param($h, $p, $proxy) @{ type = 'ssh'; host = $h; port = $p; proxy = @{ storeId = $proxy }; identity = @{ type = 'ref'; ref = @{ storeId = $ident } } } }
    XStore '10000000-0000-4000-8000-000000000001' @{ name = 'bastion'; categoryUuid = $def; color = 'red' } (& $sshStore 'bastion.example.com' 22 $local)
    XStore '10000000-0000-4000-8000-000000000002' @{ name = 'inner'; categoryUuid = $work } (& $sshStore '192.0.2.20' 2222 '10000000-0000-4000-8000-000000000001')
    XStore '20000000-0000-4000-8000-000000000001' @{ name = 'c1' } @{ type = 'docker'; containerName = 'c1' }

    # Files for the FTP listing.
    'Hello' | Set-Content (Join-Path $ftpRoot 'README.txt')
    New-Item -ItemType Directory (Join-Path $ftpRoot 'backups') | Out-Null
    New-Item -ItemType Directory (Join-Path $ftpRoot 'www') | Out-Null
    [IO.File]::WriteAllBytes((Join-Path $ftpRoot 'database-dump-2026-12-13.sql.gz'), (New-Object byte[] 4194304))
    'x' | Set-Content (Join-Path $ftpRoot 'a-very-long-file-name-that-should-be-truncated-somewhere-in-the-listing.log')

    $procs += Start-Process (Join-Path $bin 'examples\echo_server.exe') -ArgumentList 2222 -PassThru -WindowStyle Hidden
    $procs += Start-Process (Join-Path $bin 'examples\echo_server.exe') -ArgumentList 2223 -PassThru -WindowStyle Hidden
    $procs += Start-Process (Join-Path $bin 'examples\audit_ftp.exe') -ArgumentList "`"$ftpRoot`"", 2121 -PassThru -WindowStyle Hidden
    if ($Readme) {
        $procs += Start-Process (Join-Path $bin 'examples\demo_server.exe') -PassThru -WindowStyle Hidden
        $env:RIFT_TOUR_README = '1'
    }
    Start-Sleep -Milliseconds 800

    $env:USERPROFILE = $home_
    $env:RIFT_TOUR_OUT = $Out
    $env:RIFT_TOUR_FIXTURES = $fx
    $env:RIFT_TOUR_ONLY = $Only
    $rift = Start-Process (Join-Path $app 'rift.exe') -PassThru -RedirectStandardError (Join-Path $Out 'tour.log')
    $procs += $rift
    if (-not $rift.WaitForExit(600000)) { Write-Warning 'tour timed out' }
    Get-Content (Join-Path $Out 'tour.log') | Select-String 'tour:'
}
finally {
    foreach ($p in $procs) { if (-not $p.HasExited) { Stop-Process -Id $p.Id -Force } }
    Start-Sleep -Milliseconds 300
    Remove-Item -Recurse -Force $root -ErrorAction SilentlyContinue
}
