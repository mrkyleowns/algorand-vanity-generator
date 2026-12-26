# Builds the desktop app and its installer
$ErrorActionPreference = 'Stop'
$portable = Join-Path $PSScriptRoot '.tools\node'
if (Test-Path "$portable\node.exe") { $env:Path = "$portable;$env:Path" }
if (-not (Get-Command node -ErrorAction SilentlyContinue)) { throw 'Node.js was not found. Install it from https://nodejs.org' }

# Keep the folder names of this computer, and so the user name, out of the program
$cargo = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $env:USERPROFILE '.cargo' }
$env:CARGO_ENCODED_RUSTFLAGS = "--remap-path-prefix=$cargo=cargo", "--remap-path-prefix=$PSScriptRoot=algorand-vanity" -join [char]0x1f

Push-Location (Join-Path $PSScriptRoot 'desktop')
try {
    npm.cmd ci --no-fund --no-audit
    if ($LASTEXITCODE) { throw 'Installing the npm packages failed' }
    npm.cmd run tauri build
    if ($LASTEXITCODE) { throw 'The build failed' }
} finally {
    Pop-Location
}
Get-ChildItem (Join-Path $PSScriptRoot 'target\release\bundle\nsis\*.exe') | ForEach-Object { "Installer: $($_.FullName)" }
