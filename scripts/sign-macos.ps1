# Sign checked binaries, never run them here. The tool must already be built
# from trusted sources. Keep the private key outside this checkout.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidatePattern('^\d{8}T\d{6}Z-[0-9a-f]{7,40}$')][string]$Build,
    [Parameter(Mandatory)][string]$Packages,
    [Parameter(Mandatory)][string]$Tool,
    [string]$SigningKeyFile
)
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path -LiteralPath $Packages).Path
$toolPath = (Resolve-Path -LiteralPath $Tool).Path
$manifest = Join-Path $root 'vilicus-release-macos.json'
$keyArgs = @()
if ($SigningKeyFile) { $keyArgs = @('--key-file', $SigningKeyFile) }
elseif (!$env:VILICUS_SIGNING_KEY) { throw 'Set -SigningKeyFile or VILICUS_SIGNING_KEY' }
if (Test-Path -LiteralPath $manifest) { throw 'Use a fresh package directory' }
$work = [IO.Directory]::CreateTempSubdirectory('vilicus-mac-')
try {
    $files = @()
    $archives = @()
    foreach ($arch in 'arm64', 'x64') {
        $path = Join-Path $root "vilicus-$Build-macos-$arch.zip"
        $archives += $path
        $dir = $work.CreateSubdirectory($arch)
        $binary = Join-Path $dir.FullName 'vilicus'
        $zip = [IO.Compression.ZipFile]::OpenRead($path)
        try {
            $expected = 'vilicus','LICENSE','Cascadia-LICENSE.txt','xterm-LICENSE.txt'
            if (Compare-Object $expected $zip.Entries.FullName -CaseSensitive) {
                throw "Unexpected archive entries for $arch"
            }
            $entry = $zip.GetEntry('vilicus')
            if ($entry.Length -lt 32 -or $entry.Length -gt 200MB -or
                (($entry.ExternalAttributes -shr 16) -band 0xf1ff) -ne 0x81ed) {
                throw "Expected a regular executable with mode 0755 for $arch"
            }
            [IO.Compression.ZipFileExtensions]::ExtractToFile($entry, $binary)
        } finally { $zip.Dispose() }
        $files += '--file', "macos/$arch=$binary"
    }

    & $toolPath sign --build $Build --out $manifest @keyArgs @files
    if ($LASTEXITCODE) { throw 'macOS manifest signing failed' }
    & $toolPath verify $manifest @files
    if ($LASTEXITCODE) { throw 'The macOS manifest is not trusted by the compiled publisher keys' }

    foreach ($path in $archives) {
        $zip = [IO.Compression.ZipFile]::Open($path, [IO.Compression.ZipArchiveMode]::Update)
        try {
            [IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip, $manifest, 'vilicus-release-macos.json') | Out-Null
        } finally { $zip.Dispose() }
    }
} finally {
    $work.Delete($true)
}
