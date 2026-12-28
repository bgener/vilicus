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
# ZipArchive.Update on Windows rewrites the "version made by" OS to DOS,
# even when it preserves 0755 in the external attributes. Unix extractors
# then ignore the mode. These small, comment-free, non-ZIP64 packages always
# put vilicus first. Validate that layout before restoring its Unix OS byte.
function Set-MacExecutableOrigin([string]$Path) {
    $stream = [IO.File]::Open($Path, [IO.FileMode]::Open, [IO.FileAccess]::ReadWrite)
    try {
        $reader = [IO.BinaryReader]::new($stream)
        $stream.Position = $stream.Length - 22
        if ($reader.ReadUInt32() -ne 0x06054b50) { throw 'Unexpected ZIP end record' }
        $stream.Position = $stream.Length - 6
        $start = $reader.ReadUInt32()
        $stream.Position = $start
        if ($reader.ReadUInt32() -ne 0x02014b50) { throw 'Unexpected ZIP directory' }
        $stream.Position = $start + 28
        if ($reader.ReadUInt16() -ne 7) { throw 'Unexpected ZIP entry name length' }
        $stream.Position = $start + 46
        if ([Text.Encoding]::ASCII.GetString($reader.ReadBytes(7)) -cne 'vilicus') {
            throw 'The first ZIP entry must be vilicus'
        }
        $stream.Position = $start + 5
        $stream.WriteByte(3)
    } finally { $stream.Dispose() }
}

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
            if ($zip.Entries[0].FullName -cne 'vilicus' -or
                (Compare-Object $expected $zip.Entries.FullName -CaseSensitive)) {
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
        if ($IsWindows) { Set-MacExecutableOrigin $path }
    }
} finally {
    $work.Delete($true)
}
