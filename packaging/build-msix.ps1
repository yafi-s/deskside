# Makes dist\Deskside.msix, the package to upload to Partner Center.
#
# It needs a finished Deskside.exe and the Windows SDK, and installs nothing.
# The package is not signed: the Store does that after certification.
param(
    [string]$Exe = "$PSScriptRoot\..\dist\Deskside.exe",
    # Where the files are laid out before packing. Has to be new or empty.
    [string]$Stage = "$PSScriptRoot\..\dist\msix-$(Get-Date -Format yyyyMMdd-HHmmss)"
)
$ErrorActionPreference = 'Stop'

$bin = "${env:ProgramFiles(x86)}\Windows Kits\10\bin"
$tools = Get-ChildItem "$bin\10.*\x64\makeappx.exe" -ErrorAction SilentlyContinue |
    Where-Object { Test-Path "$($_.DirectoryName)\makepri.exe" } |
    Sort-Object { [version]$_.Directory.Parent.Name } | Select-Object -Last 1
if (-not $tools) { throw "The Windows SDK is missing: no makeappx.exe under $bin" }
$tools = $tools.DirectoryName
if (-not (Test-Path $Exe)) { throw "There is no $Exe. Build it first: cargo build --release -p deskside" }

$manifest = [xml](Get-Content "$PSScriptRoot\AppxManifest.xml" -Raw)
$version = $manifest.Package.Identity.Version
if ($version -notmatch '^[1-9]\d*\.\d+\.\d+\.0$') { throw "The Store refuses version $version. It cannot start with 0 and has to end in .0" }
if ($manifest.Package.Identity.Publisher -match '^CN=\s*CN=') { throw 'Publisher in AppxManifest.xml has CN= twice' }

if ((Test-Path $Stage) -and (Get-ChildItem $Stage)) { throw "$Stage is not empty" }
$Stage = (New-Item -ItemType Directory -Force $Stage).FullName
Copy-Item $Exe "$Stage\Deskside.exe"
Copy-Item "$PSScriptRoot\AppxManifest.xml" $Stage
Copy-Item "$PSScriptRoot\assets" $Stage -Recurse

function Invoke-Tool([string]$name) {
    $output = & "$tools\$name.exe" @args
    if ($LASTEXITCODE) { $output | Write-Host; throw "$name failed with code $LASTEXITCODE" }
}
# The index that lets Windows pick the right size of each logo.
$config = "$Stage.priconfig.xml"
Invoke-Tool makepri createconfig /cf $config /dq en-US /o
# Left in, this would spread the index over several files meant for bundles.
$settings = [xml](Get-Content $config -Raw)
$split = $settings.resources.SelectSingleNode('packaging')
if ($split) { [void]$settings.resources.RemoveChild($split); $settings.Save($config) }
Invoke-Tool makepri new /pr $Stage /cf $config /mn "$Stage\AppxManifest.xml" /of "$Stage\resources.pri" /o

$package = Join-Path (Resolve-Path "$PSScriptRoot\..\dist") 'Deskside.msix'
Invoke-Tool makeappx pack /d $Stage /p $package /o
"Made $package, version $version, $([math]::Round((Get-Item $package).Length / 1MB, 1)) MB"
"Laid out in $Stage"
if ($manifest.OuterXml -match '="(CN=)?PUT-|>PUT-') { Write-Warning 'The PUT-... values in AppxManifest.xml are not filled in, so this package is only good for testing.' }
