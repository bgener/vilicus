# Offline regression checks: the publisher's signing key is never in the environment while cargo
# runs, as a build runs code of every dependency (build scripts, macros).
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)

# The release workflow: only the signing step has the secret, and it builds nothing.
$workflow = Get-Content -Raw (Join-Path $root '.github/workflows/release-build.yml')
$steps = @($workflow -split '(?m)^      - ' | Where-Object { $_ -match 'secrets\.VILICUS_SIGNING_KEY' })
if ($steps.Count -ne 1 -or $steps[0] -notmatch '^name: Sign the release manifest') {
    throw 'Only the signing step may have the signing key'
}
if ($steps[0] -match '(?m)^\s*(\$\w+ = )?(cargo|rustup|rustc) ') { throw "The signing step runs $($Matches[2])" }
'Release workflow check passed.'

# The Mac packaging step can access Apple secrets only after cargo exits.
$apple = @($workflow -split '(?m)^      - ' | Where-Object { $_ -match 'secrets\.MACOS_' })
if ($apple.Count -ne 1 -or $apple[0] -notmatch '^name: Code sign and package' -or
    $apple[0] -match '(cargo|rustup|rustc) ') { throw 'Unexpected Apple credential exposure' }

# Exercise the offline packager with dummy ZIPs and a test signer. Updating the
# ZIP must preserve executable mode and include exactly one copy of the manifest.
$mac = [IO.Directory]::CreateTempSubdirectory('vilicus-mac-test-')
try {
    $id = '20261209T120000Z-abcdef1'
    $tool = Join-Path $mac.FullName 'signer.ps1'
    Set-Content $tool {
        if ($args[0] -eq 'sign') {
            if ($args -notcontains '--key-file') { throw 'No offline key specified' }
            Set-Content $args[$args.IndexOf('--out') + 1] '{}'
        } elseif ($args[0] -ne 'verify') { throw 'Unexpected signer command' }
        exit 0
    }
    foreach ($arch in 'arm64', 'x64') {
        $path = Join-Path $mac.FullName "vilicus-$id-macos-$arch.zip"
        $zip = [IO.Compression.ZipFile]::Open($path, [IO.Compression.ZipArchiveMode]::Create)
        try {
            foreach ($name in 'vilicus','LICENSE','Cascadia-LICENSE.txt','xterm-LICENSE.txt') {
                $entry = $zip.CreateEntry($name)
                $entry.ExternalAttributes = 0x81ed0000
                $stream = $entry.Open()
                try { $stream.Write([byte[]]::new(64), 0, 64) } finally { $stream.Dispose() }
            }
        } finally { $zip.Dispose() }
    }
    & (Join-Path $root 'scripts/sign-macos.ps1') -Build $id -Packages $mac.FullName -Tool $tool -SigningKeyFile 'test'
    foreach ($archive in $mac.GetFiles('*.zip')) {
        if ($IsWindows) {
            $listing = tar -tvf $archive.FullName vilicus
            if ($LASTEXITCODE -or $listing -notmatch '^-rwxr-xr-x ') {
                throw 'Mac executable lost its Unix permissions after packaging on Windows'
            }
        }
        $zip = [IO.Compression.ZipFile]::OpenRead($archive.FullName)
        try {
            if ($zip.Entries.Count -ne 5 -or !$zip.GetEntry('vilicus-release-macos.json') -or
                $zip.GetEntry('vilicus').ExternalAttributes -ne 0x81ed0000) { throw 'Invalid signed Mac ZIP' }
        } finally { $zip.Dispose() }
    }
    'macOS packaging checks passed.'
} finally { $mac.Delete($true) }

# build-release.ps1 only runs on Windows.
if (!$IsWindows) { return }

function git {
    $global:LASTEXITCODE = 0
    if ($args[0] -eq 'rev-parse') { 'abc1234' }
}
function rustup { $global:LASTEXITCODE = 0 }
function cargo {
    $global:LASTEXITCODE = 0
    $command = $args -join ' '
    $cargoCalls.Add($command)
    if (Test-Path Env:VILICUS_SIGNING_KEY) { $leaks.Add($command) }
    if ($command -like 'build *vilicus-release*') {
        @{ reason = 'compiler-artifact'; target = @{ name = 'vilicus-release' }; executable = $signer } |
            ConvertTo-Json -Compress
    } elseif ($command -match '^run .*?\b(sign|verify) ') {
        $rest = $args[$args.IndexOf($Matches[1])..($args.Count - 1)]
        & $signer @rest
    }
}

$work = Join-Path ([IO.Path]::GetTempPath()) "vilicus-signing-key-$PID"
$savedKey = $env:VILICUS_SIGNING_KEY
try {
    foreach ($file in 'LICENSE', 'assets/fonts/Cascadia-LICENSE.txt', 'crates/web/static/vendor/LICENSE') {
        [void](New-Item -ItemType File -Force (Join-Path $work $file))
    }
    [void](New-Item -ItemType Directory (Join-Path $work 'scripts'))
    Copy-Item (Join-Path $root 'scripts/build-release.ps1') (Join-Path $work 'scripts')
    Set-Content (Join-Path $work 'scripts/dev-env.ps1') ''
    # Stands in for the build: an "exe" with the PE machine and the stamp the script looks for.
    Set-Content (Join-Path $work 'scripts/release-binary.ps1') @'
param([string]$Target)
cargo build --release -p vilicus | Out-Null
$arm = !$Target -and [Runtime.InteropServices.RuntimeInformation]::OSArchitecture -eq 'Arm64'
$bytes = [byte[]]::new(0x80)
$bytes[0x3C] = 0x40
[BitConverter]::GetBytes([uint16]$(if ($arm) { 0xAA64 } else { 0x8664 })).CopyTo($bytes, 0x44)
$bytes += [Text.Encoding]::Latin1.GetBytes("VILICUS-STAMP-v1|$env:VILICUS_BUILD|1|END")
$file = Join-Path $PSScriptRoot 'built.exe'
[IO.File]::WriteAllBytes($file, $bytes)
$file
'@
    # Stands in for vilicus-release: notes what it was run with, and writes the manifest.
    $signer = Join-Path $work 'signer.ps1'
    Set-Content $signer @'
"$($args[0]) key=$env:VILICUS_SIGNING_KEY file=$($args -contains '--key-file')" | Add-Content (Join-Path $PSScriptRoot 'signer.log')
if ($args[0] -eq 'sign') { Set-Content $args[$args.IndexOf('--out') + 1] '{}' }
exit 0
'@
    $keyFile = Join-Path $work 'test.key'
    Set-Content $keyFile 'key in a file'

    foreach ($case in 'environment', 'key file') {
        $cargoCalls = [System.Collections.Generic.List[string]]::new()
        $leaks = [System.Collections.Generic.List[string]]::new()
        $log = Join-Path $work 'signer.log'
        Remove-Item $log -ErrorAction SilentlyContinue
        # Also set when a file is given: the caller's variable must not reach a build either way.
        $env:VILICUS_SIGNING_KEY = 'test key'
        $keyArgs = if ($case -eq 'key file') { @{ SigningKeyFile = $keyFile } } else { @{} }
        & (Join-Path $work 'scripts/build-release.ps1') -Publish @keyArgs | Out-Null
        if ($leaks.Count) { throw "$case`: cargo ran with the signing key: $($leaks -join '; ')" }
        if (!$cargoCalls.Count) { throw "$case`: cargo didn't run" }
        $expected = if ($case -eq 'key file') { 'sign key= file=True' } else { 'sign key=test key file=False' }
        $ran = @(Get-Content $log)
        if (($ran -join '; ') -ne "$expected; verify key= file=False") { throw "$case`: the signer ran as: $($ran -join '; ')" }
        if ($env:VILICUS_SIGNING_KEY -ne 'test key') { throw "$case`: the caller's environment changed" }
        if (!(Test-Path (Join-Path $work 'dist/x64/vilicus-release.json'))) { throw "$case`: no manifest in dist" }
    }
} finally {
    if ($null -eq $savedKey) { Remove-Item Env:VILICUS_SIGNING_KEY -ErrorAction SilentlyContinue }
    else { $env:VILICUS_SIGNING_KEY = $savedKey }
    Remove-Item -Recurse -Force $work -ErrorAction SilentlyContinue
}
'Local release script check passed.'
