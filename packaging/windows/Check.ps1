param(
    [Parameter(Mandatory)][string]$Path,
    [Parameter(Mandatory)][string]$Version,
    [switch]$Signed
)
$ErrorActionPreference = 'Stop'
$item = Get-Item -LiteralPath $Path
$v = $item.VersionInfo
# Inno Setup pads VERSIONINFO strings with spaces.
foreach ($field in 'ProductName','CompanyName','ProductVersion','FileVersion') {
    $expected = if ($field -in 'ProductName','CompanyName') { 'Ondaero' } else { $Version }
    if ($v.$field.Trim() -cne $expected) { throw "Invalid $field in $Path" }
}
$sig = Get-AuthenticodeSignature -LiteralPath $item.FullName
Write-Host "$($item.Name) / Ondaero $Version / $($sig.Status)"
if (!$Signed) {
    if ($sig.Status -ne 'NotSigned') { throw 'Unexpected signature on build input' }
    return
}
if ($sig.Status -ne 'Valid' -or !$sig.TimeStamperCertificate -or $sig.SignatureType -ne 'Authenticode') {
    throw 'A trusted embedded signature and timestamp are required'
}
if (!$env:EXPECTED_SUBJECT -or $sig.SignerCertificate.Subject -cne $env:EXPECTED_SUBJECT) {
    throw 'Unexpected certificate subject'
}
$tool = Get-ChildItem "$([Environment]::GetFolderPath('ProgramFilesX86'))\Windows Kits\10\bin\10.*\x64\signtool.exe" |
    Sort-Object { [version]$_.Directory.Parent.Name } -Descending | Select-Object -First 1
if (!$tool) { throw 'Windows SDK SignTool required' }
& $tool.FullName verify /pa /all /tw /v $item.FullName
if ($LASTEXITCODE -ne 0) { throw 'SignTool warning or error' }
