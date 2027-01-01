# The checks a release waits for. Run from the repository root in PowerShell 7, on a desktop (windows are made, but not
# shown in front). What passed is written to target/gate.json with the commit; Pack.ps1 makes an installer only of it.
# What each check proves, and what a person still has to look at: docs/release-check.md.
$ErrorActionPreference = 'Stop'
$out = (New-Item -ItemType Directory -Force 'target/gate').FullName
$note = 'target/gate.json'
Remove-Item $note -ErrorAction Ignore

function Get-Changes { git status --porcelain --untracked-files=no }
if (Get-Changes) { throw 'Commit first: what is checked must be what is released' }
$commit = git rev-parse HEAD
if ($LASTEXITCODE) { throw 'Cannot read the commit' }
$env:RUSTUP_TOOLCHAIN = '1.100.1'

Write-Host 'Format'
cargo fmt --all --check
if ($LASTEXITCODE) { throw 'Format' }

Write-Host 'Lint'
$target = $env:CARGO_TARGET_DIR
$env:CARGO_TARGET_DIR = "$out/lint"
cargo +stable clippy --locked -p ondaero-windows --all-targets -- -D warnings
$failed = $LASTEXITCODE
$env:CARGO_TARGET_DIR = $target
if ($failed) { throw 'Lint' }

Write-Host 'Tests'
cargo test --locked -p ondaero-windows
if ($LASTEXITCODE) { throw 'Tests' }

# The windows, each test in a process of its own: they share the clipboard, the theme and the hub's note.
$exe = cargo test --locked -p ondaero-windows --no-run --message-format json 2>$null |
    ForEach-Object { try { $_ | ConvertFrom-Json } catch {} } |
    Where-Object { $_.reason -eq 'compiler-artifact' -and $_.profile.test -and $_.executable } |
    Select-Object -Last 1 -ExpandProperty executable
if (!$exe) { throw 'No test program' }
$names = & $exe --list --ignored | Where-Object { $_ -match '^win::(tasks_window::.*|settings_window::tests::every_page_is_drawn_to_a_file|nav::catalogue::.*): test$' } |
    ForEach-Object { $_ -replace ': test$' }
$all = & $exe --list | ForEach-Object { if ($_ -match '([a-z0-9_]+): test$') { $Matches[1] } }
$gone = [regex]::Matches((Get-Content docs/release-check.md -Raw), '`([a-z0-9]+(?:_[a-z0-9]+){2,})`') |
    ForEach-Object { $_.Groups[1].Value } | Where-Object { $_ -cnotin $all }
if ($gone) { throw "docs/release-check.md names tests that are not there: $($gone -join ', ')" }
# Fewer than there were means some were lost, not that all is well.
if ($names.Count -lt 25) { throw "Only $($names.Count) window tests found" }
$run = "$out/run"
Remove-Item -Recurse -Force $run -ErrorAction Ignore
$null = New-Item -ItemType Directory "$run/bin", "$run/home", "$run/pictures"
# A task is given to a program called codex: this one only writes down what it was told, and waits.
@'
use std::io::Write;
fn main() {
    let mut told = std::fs::File::create("told.txt").unwrap();
    let words: Vec<String> = std::env::args().skip(1).collect();
    let run = std::env::var("ONDAERO_RUN").unwrap_or_default();
    write!(told, "{run}\n{}", words.join("\n")).unwrap();
    drop(told);
    for _ in 0..600 {
        if std::path::Path::new("leave").exists() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}
'@ | Set-Content "$run/bin/codex.rs"
rustc "$run/bin/codex.rs" -o "$run/bin/codex.exe"
if ($LASTEXITCODE) { throw 'The stand-in for codex was not built' }
$before = $env:PATH, $env:ONDAERO_TEST_HOME, $env:ONDAERO_PICTURES, $env:ONDAERO_LOOKS
$bad = @()
try {
    $env:PATH = "$run/bin;$env:PATH"
    $env:ONDAERO_TEST_HOME = "$run/home"
    $env:ONDAERO_PICTURES = "$run/pictures"
    # A shared part that looks different from the picture kept of it stops the gate (Looks.ps1, docs/design.md).
    $env:ONDAERO_LOOKS = (New-Item -ItemType Directory -Force 'target/looks/kept').FullName
    foreach ($name in $names) {
        $said = "$run/$(($name -split '::')[-1]).txt"
        $test = Start-Process $exe -ArgumentList '--ignored', '--exact', $name, '--test-threads=1' -PassThru -NoNewWindow `
            -RedirectStandardOutput $said -RedirectStandardError "$said.err"
        $null = $test.Handle
        $ended = $test.WaitForExit(240000)
        if (!$ended) { $test.Kill() }
        $passed = $ended -and $test.ExitCode -eq 0 -and (Select-String -Quiet 'ok\. 1 passed' $said)
        Write-Host "$(if ($passed) { 'ok    ' } else { 'FAILED' }) $name"
        if (!$passed) { $bad += $name }
    }
} finally {
    $env:PATH, $env:ONDAERO_TEST_HOME, $env:ONDAERO_PICTURES, $env:ONDAERO_LOOKS = $before
}
if ($bad) { throw "Window tests failed: $($bad -join ', '). What they said is in $run" }
if ((Get-Changes) -or (git rev-parse HEAD) -ne $commit) { throw 'The files changed while they were checked' }
@{ commit = $commit; windowTests = $names.Count; at = (Get-Date -Format o) } | ConvertTo-Json | Set-Content $note
Write-Host "Passed: $commit. Pictures to look at: $run/pictures"
