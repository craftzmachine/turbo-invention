param(
    [Parameter(Mandatory = $true)]
    [string] $GhostscriptRoot,
    [string] $Destination = "dist\PDF Compressor"
)

$ErrorActionPreference = "Stop"
$projectRoot = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
$ghostscriptSource = (Resolve-Path -LiteralPath $GhostscriptRoot).Path
$releaseExe = Join-Path $projectRoot "target\release\pdf-compressor.exe"
$destinationPath = [System.IO.Path]::GetFullPath((Join-Path $projectRoot $Destination))
$projectPrefix = $projectRoot.TrimEnd([System.IO.Path]::DirectorySeparatorChar) + [System.IO.Path]::DirectorySeparatorChar

if (-not $destinationPath.StartsWith($projectPrefix, [System.StringComparison]::OrdinalIgnoreCase)) {
    throw "Destination must be inside the project folder."
}
if (-not (Test-Path -LiteralPath $releaseExe -PathType Leaf)) {
    throw "Release executable not found. Build it first with: cargo build --release"
}
if (-not (Test-Path -LiteralPath (Join-Path $ghostscriptSource "bin\gswin64c.exe") -PathType Leaf)) {
    throw "GhostscriptRoot must be a 64-bit Ghostscript installation folder containing bin\gswin64c.exe, lib, and Resource."
}
foreach ($requiredFolder in @("lib", "Resource")) {
    if (-not (Test-Path -LiteralPath (Join-Path $ghostscriptSource $requiredFolder) -PathType Container)) {
        throw "GhostscriptRoot is missing the required '$requiredFolder' folder."
    }
}
if (Test-Path -LiteralPath $destinationPath) {
    throw "Destination already exists; choose a new Destination to avoid overwriting files: $destinationPath"
}

New-Item -ItemType Directory -Path $destinationPath | Out-Null
Copy-Item -LiteralPath $releaseExe -Destination (Join-Path $destinationPath "PDF Compressor.exe")
Copy-Item -LiteralPath (Join-Path $projectRoot "assets\pdf-compressor.ico") -Destination (Join-Path $destinationPath "PDF Compressor.ico")
$ghostscriptDestination = Join-Path $destinationPath "ghostscript"
New-Item -ItemType Directory -Path $ghostscriptDestination | Out-Null
Copy-Item -Path (Join-Path $ghostscriptSource "*") -Destination $ghostscriptDestination -Recurse
Copy-Item -LiteralPath (Join-Path $projectRoot "README.md") -Destination (Join-Path $destinationPath "README.txt")

Write-Host "Portable app folder created at: $destinationPath"
Write-Host "Zip this folder to share it. Keep the bundled Ghostscript license and documentation files intact."
