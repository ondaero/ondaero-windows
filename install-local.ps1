# SPDX-License-Identifier: GPL-3.0-or-later
# Builds Ondaero for Windows and puts it in %LOCALAPPDATA%\Programs\Ondaero (the folder the setup uses), then starts
# it. Its first start moves Isle's settings (%APPDATA%\Isle) over and takes Isle's place in the Run list.
$ErrorActionPreference = 'Stop'
$env:Path = "$env:USERPROFILE\.cargo\bin;$env:Path"
Set-Location $PSScriptRoot
cargo build --release
if ($LASTEXITCODE -ne 0) { throw 'Build failed' }
$dir = "$env:LOCALAPPDATA\Programs\Ondaero"
New-Item -ItemType Directory -Force $dir | Out-Null
# The one running now, and Isle, which Ondaero replaces.
Stop-Process -Name ondaero, isle -Force -ErrorAction SilentlyContinue
Start-Sleep 2
Copy-Item "$PSScriptRoot\target\release\ondaero.exe" "$dir\ondaero.exe" -Force
Start-Process "$dir\ondaero.exe"
Write-Host 'Ondaero rebuilt and started.'
