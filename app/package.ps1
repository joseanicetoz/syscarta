# Makes the Windows installer with Velopack, in target\installer.
# Needs Velopack's tool, the same version as the crate in Cargo.toml:
#   dotnet tool install -g vpk --version 1.2.161
$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot

function Invoke-Step([string]$Program, [string[]]$Arguments) {
    & $Program @Arguments
    if ($LASTEXITCODE -ne 0) { throw "$Program failed with code $LASTEXITCODE" }
}

$version = (Select-String -Path Cargo.toml -Pattern '^version = "(.+)"').Matches[0].Groups[1].Value
Invoke-Step cargo @('build', '--locked', '--release')

# Only what people should get, not all of Cargo's output.
$files = 'target\installer-files'
if (Test-Path $files) { Remove-Item $files -Recurse -Force }
New-Item -ItemType Directory $files | Out-Null
Copy-Item target\release\syscarta.exe $files
Copy-Item ..\LICENSE "$files\LICENSE.txt"
Copy-Item assets\fonts\OFL.txt "$files\Barlow-font-license.txt"

# The same version can be packed again, but Velopack will not replace it.
$output = 'target\installer'
if (Test-Path $output) { Remove-Item $output -Recurse -Force }
Invoke-Step vpk @(
    '--skip-updates', 'pack',
    '--packId', 'syscarta',
    '--packVersion', $version,
    '--runtime', 'win-x64',
    '--packTitle', 'syscarta',
    '--packAuthors', 'Jose Aniceto',
    '--packDir', $files,
    '--mainExe', 'syscarta.exe',
    '--icon', 'assets\icon\icon.ico',
    '--msi',
    '--msiDialogBackground', 'assets\icon\msi-background.bmp',
    '--msiTopBanner', 'assets\icon\msi-banner.bmp',
    '--outputDir', $output
)
Get-ChildItem $output | Select-Object Name, Length
