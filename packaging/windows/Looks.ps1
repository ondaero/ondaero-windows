# Draws the window's shared parts and says which look different from the pictures kept (docs/design.md). Run from the
# repository root in PowerShell 7. What is drawn for the first time is kept; -Keep takes everything as it looks now.
param([switch]$Keep)
$ErrorActionPreference = 'Stop'
$kept = (New-Item -ItemType Directory -Force 'target/looks/kept').FullName
$now = (New-Item -ItemType Directory -Force 'target/looks/now').FullName
if ($Keep) { Remove-Item "$kept/parts-*.bmp" }
$before = $env:ONDAERO_PICTURES, $env:ONDAERO_LOOKS
try {
    $env:ONDAERO_PICTURES, $env:ONDAERO_LOOKS = $now, $kept
    cargo test --locked -p ondaero-windows every_shared_part_is_drawn_to_a_file -- --ignored
    if ($LASTEXITCODE) { throw "Something looks different, or was not drawn. Now: $now, before: $kept. Meant? Looks.ps1 -Keep" }
} finally {
    $env:ONDAERO_PICTURES, $env:ONDAERO_LOOKS = $before
}
Write-Host "As kept. Pictures: $now"
