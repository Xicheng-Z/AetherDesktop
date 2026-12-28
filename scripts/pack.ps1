# Run from the source tree after npm.cmd run desktop.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Destination,
    [string]$Executable
)
$ErrorActionPreference = 'Stop'
$project = Split-Path -Parent $PSScriptRoot
if (!$Executable) {
    $target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $project 'src-tauri\target' }
    $Executable = Join-Path $target 'release\aether-desktop.exe'
}
$exe = Get-Item -LiteralPath $Executable
$version = $exe.VersionInfo.ProductVersion
if ($exe.VersionInfo.ProductName -ne 'Aether Desktop' -or $version -ne '0.1.9') {
    throw 'Expected Aether Desktop 0.1.9'
}
$folder = [IO.Directory]::CreateDirectory($Destination).FullName
$name = "Aether-Desktop-$version-windows-x64-portable"
$path = Join-Path $folder "$name.zip"
Add-Type -AssemblyName System.IO.Compression
Add-Type -AssemblyName System.IO.Compression.FileSystem
$archive = [System.IO.Compression.ZipFile]::Open($path, [System.IO.Compression.ZipArchiveMode]::Create)
try {
    $files = [ordered]@{
        'aether-desktop.exe' = $exe.FullName
        'README.md' = Join-Path $project 'docs\portable.md'
        'LICENSE' = Join-Path $project 'LICENSE'
        'THIRD-PARTY-NOTICES.txt' = Join-Path $project 'THIRD-PARTY-NOTICES.txt'
    }
    foreach ($entry in $files.GetEnumerator()) {
        $null = [System.IO.Compression.ZipFileExtensions]::CreateEntryFromFile(
            $archive, $entry.Value, "$name/$($entry.Key)", [IO.Compression.CompressionLevel]::Optimal)
    }
    $null = $archive.CreateEntry("$name/portable.flag")
} finally {
    $archive.Dispose()
}
Get-FileHash -LiteralPath $path -Algorithm SHA256
