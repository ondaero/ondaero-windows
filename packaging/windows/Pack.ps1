param([string]$Source = 'target/x86_64-pc-windows-msvc/release', [string]$Compiler, [switch]$SignedInput)
$ErrorActionPreference = 'Stop'
# An installer made by hand is of a commit Gate.ps1 passed. GitHub has no desktop for the windows: it runs the other tests.
if (!$env:GITHUB_ACTIONS) {
    $gate = Get-Content 'target/gate.json' -Raw -ErrorAction Ignore | ConvertFrom-Json
    if (!$gate -or $gate.commit -cne (git rev-parse HEAD) -or (git status --porcelain --untracked-files=no)) {
        throw 'This commit has not passed the release checks. Run packaging/windows/Gate.ps1 first'
    }
}
$metadata = cargo metadata --locked --no-deps --format-version 1 | ConvertFrom-Json
if ($LASTEXITCODE) { throw 'Cannot read version' }
$version = $metadata.packages[0].version
$source = (Resolve-Path $Source).Path
if (!$Compiler) {
    $tmp = $env:RUNNER_TEMP
    if (!$tmp) { throw 'Specify -Compiler with the local path to ISCC.exe' }
    $url = 'https://github.com/jrsoftware/issrc/releases/download/is-6_7_3/innosetup-6.7.3.exe'
    Invoke-WebRequest $url -OutFile "$tmp\inno.exe"
    if ((Get-FileHash "$tmp\inno.exe").Hash -ne '9c73c3bae7ed48d44112a0f48e66742c00090bdb5bef71d9d3c056c66e97b732') {
        throw 'Inno Setup hash mismatch'
    }
    $install = Start-Process "$tmp\inno.exe" -Wait -PassThru -WindowStyle Hidden -ArgumentList "/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /CURRENTUSER /DIR=""$tmp\inno"""
    if ($install.ExitCode) { throw 'Inno installation failed' }
    $Compiler = "$tmp\inno\ISCC.exe"
}
& "$PSScriptRoot/Check.ps1" "$source\ondaero.exe" $version -Signed:$SignedInput
$out = New-Item -ItemType Directory -Force -Path 'target/setup'
& $Compiler /Qp "/DVersion=$version" "/DSource=$source" "/O$($out.FullName)" "$PSScriptRoot\ondaero.iss"
if ($LASTEXITCODE) { throw 'ISCC failed' }
& "$PSScriptRoot/Check.ps1" "$out\ondaero-$version-windows-x64-setup.exe" $version
