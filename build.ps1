$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot
if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
    throw 'Install Rust via https://rustup.rs/ and Visual Studio Build Tools with Desktop development with C++, then reopen PowerShell.'
}
cargo test
if ($LASTEXITCODE -ne 0) { throw 'Tests failed.' }
cargo build --release
if ($LASTEXITCODE -ne 0) { throw 'Release build failed.' }
Write-Host 'Built target\release\moledisk.exe. The prototype has no disk-writing operations.'
