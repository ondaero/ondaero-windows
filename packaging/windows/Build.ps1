# Run from the repository root in PowerShell 7.
$ErrorActionPreference = 'Stop'
if ($env:ISLE_PUBLISHER) { throw 'Identity MSIX is outside this build profile.' }
if ($env:GITHUB_ACTIONS) {
    rustup toolchain install 1.100.1 --profile minimal
    if ($LASTEXITCODE) { throw 'Rust installation failed' }
}
if ((rustc -V) -notmatch '^rustc 1\.100\.1 ') { throw 'Unexpected Rust version' }
$metadata = cargo metadata --no-deps --locked --format-version 1 | ConvertFrom-Json
if ($LASTEXITCODE) { throw 'Cannot read Cargo metadata' }
$version = $metadata.packages[0].version
if ($version -cnotmatch '^\d+\.\d+\.\d+$') { throw 'Expected a stable numeric version' }
if ($env:GITHUB_REF_TYPE -eq 'tag' -and $env:GITHUB_REF_NAME -cne "v$version") { throw 'Version/tag mismatch' }
cargo build --release --locked --target x86_64-pc-windows-msvc
if ($LASTEXITCODE) { throw 'Build failed' }
$source = 'target/x86_64-pc-windows-msvc/release'
if (Get-ChildItem $source -File | Where-Object { $_.Extension -in '.exe','.dll' -and $_.Name -cne 'ondaero.exe' }) {
    throw 'New binary requires provenance review and an explicit signing rule'
}
& "$PSScriptRoot/Check.ps1" "$source/ondaero.exe" $version
if ($env:GITHUB_OUTPUT) { "version=$version" >> $env:GITHUB_OUTPUT }
