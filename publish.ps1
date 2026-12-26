# Publishes a new version of Phone Drop. Everyone who has it is then offered the update.
#
#   powershell -ExecutionPolicy Bypass -File publish.ps1 0.2.0
#
# It runs the quick tests, sends the version to GitHub, waits while GitHub builds the program (about 5
# minutes), signs it and announces it. If it stops halfway, run it again.
param([Parameter(Mandatory)][ValidatePattern('^\d+\.\d+\.\d+$')][string]$Version)

$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue' # downloads are many times slower with it
Set-Location $PSScriptRoot
$page = 'https://github.com/Inderdeep-Singh02/phone-drop/releases'

function Invoke-Step([string]$What, [scriptblock]$Step) {
    Write-Host $What
    & $Step
    if ($LASTEXITCODE) { throw "Stopped at: $What" }
}

if ((git branch --show-current) -ne 'main') { throw 'Switch to the main branch first.' }
if (git status --porcelain) { throw 'Commit your changes first.' }

if (-not (git tag --list "v$Version")) {
    $toml = [IO.File]::ReadAllText("$PSScriptRoot\Cargo.toml")
    $before = [regex]::Match($toml, '(?m)^version = "(.+?)"').Groups[1].Value
    if ([version]$Version -lt [version]$before) { throw "This is already version $before." }
    if ($Version -ne $before) {
        $toml = ([regex]'(?m)^version = ".+?"').Replace($toml, "version = `"$Version`"", 1)
        [IO.File]::WriteAllText("$PSScriptRoot\Cargo.toml", $toml)
    }
    Invoke-Step 'Testing' { cargo test --quiet }
    if (git status --porcelain) {
        Invoke-Step "Saving version $Version" { git commit --quiet --all --message "Version $Version" }
    }
    Invoke-Step 'Marking it' { git tag "v$Version" }
}
# One after the other: GitHub doesn't start building for a mark that comes along with new files.
Invoke-Step 'Sending it to GitHub' { git push --quiet origin main }
Invoke-Step 'Starting the build' { git push --quiet origin "v$Version" }

$file = Join-Path ([IO.Path]::GetTempPath()) "PhoneDrop-$Version.exe"
Write-Host "Waiting for GitHub to build it. You can watch at $($page -replace 'releases$', 'actions')"
$end = (Get-Date).AddMinutes(30)
while ($true) {
    try {
        Invoke-WebRequest "$page/download/v$Version/PhoneDrop.exe" -OutFile $file -UseBasicParsing
        break
    } catch {
        if ((Get-Date) -gt $end) { throw 'GitHub has no PhoneDrop.exe yet. See why on the page above, then run this again.' }
        Start-Sleep 15
    }
}

Invoke-Step 'Signing' { cargo run --quiet --example publish -- $Version $file }
if (git status --porcelain) {
    Invoke-Step 'Announcing it' { git add update.txt; git commit --quiet --message "Announce $Version" }
}
Invoke-Step 'Telling every Phone Drop' { git push --quiet origin main }
Remove-Item $file
Write-Host "Done. Phone Drop $Version is out: $page"
