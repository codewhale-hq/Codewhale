# Install, update, roll back or remove the Codewhale nightly channel on Windows.
# The stable codewhale command and %USERPROFILE%\.codewhale are never touched.
#
#   install-nightly.ps1 [install|update|rollback|status|uninstall]
#   install-nightly.ps1 -Version nightly-YYYYMMDD-<commit>
#   install-nightly.ps1 -From <directory or base URL>
#   install-nightly.ps1 -AllowUnsigned
#
# Layout: %USERPROFILE%\.codewhale-nightly\{versions,current.txt,home} and the
# command %USERPROFILE%\.codewhale-nightly\bin\codewhale-nightly.cmd.
param(
  [Parameter(Position = 0)][ValidateSet('install', 'update', 'rollback', 'status', 'uninstall')][string]$Action = 'install',
  [string]$Version = '',
  [string]$From = '',
  [switch]$AllowUnsigned
)
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$repo = 'codewhale-hq/Codewhale'
$root = if ($MyInvocation.MyCommand.Name -eq 'manage.ps1') {
  Split-Path -Parent $PSScriptRoot
} elseif ($env:CODEWHALE_NIGHTLY_ROOT) {
  $env:CODEWHALE_NIGHTLY_ROOT
} else {
  Join-Path $env:USERPROFILE '.codewhale-nightly'
}
if ($root -notmatch '(^|[\\/])\.codewhale-nightly([\\/]|$)') { throw 'CODEWHALE_NIGHTLY_ROOT must contain a .codewhale-nightly folder' }
$binDir = Join-Path $root 'bin'
$launcherPath = Join-Path $binDir 'codewhale-nightly.cmd'
$managerPath = Join-Path $binDir 'manage.ps1'
$currentFile = Join-Path $root 'current.txt'
$previousFile = Join-Path $root 'previous.txt'
$utf8 = New-Object System.Text.UTF8Encoding($false)

function Read-Line([string]$Path) {
  if (Test-Path -LiteralPath $Path) { return ([IO.File]::ReadAllText($Path)).Trim() }
  return ''
}
function Write-Line([string]$Path, [string]$Value) { [IO.File]::WriteAllText($Path, "$Value`r`n", $utf8) }
function Get-Digest([string]$Path) { (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant() }

$current = Read-Line $currentFile
if ($Action -eq 'status') {
  if (-not $current) { throw 'no nightly is installed' }
  "current: $current"
  $earlier = Read-Line $previousFile
  if ($earlier) { "previous: $earlier" }
  return
}
if ($Action -eq 'rollback') {
  $earlier = Read-Line $previousFile
  if (-not $current -or -not $earlier) { throw 'there is no earlier nightly to go back to' }
  if (-not (Test-Path -LiteralPath (Join-Path $root "versions\$earlier\codewhale.exe"))) { throw "$earlier is no longer on disk" }
  Write-Line $currentFile $earlier
  Write-Line $previousFile $current
  "Now on $earlier. Run the same command again to return to $current."
  return
}
if ($Action -eq 'uninstall') {
  foreach ($name in 'versions', 'bin', 'current.txt', 'previous.txt', 'allow-unsigned') {
    $path = Join-Path $root $name
    if (Test-Path -LiteralPath $path) { Remove-Item -LiteralPath $path -Recurse -Force }
  }
  "Removed the nightly binaries. Settings and sessions remain in $(Join-Path $root 'home')."
  return
}

$machine = [System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture.ToString()
$asset = switch ($machine) {
  'X64' { 'codewhale-windows-x64.exe' }
  'Arm64' { 'codewhale-windows-arm64.exe' }
  default { throw "nightlies are not built for Windows on $machine" }
}
if ($Version -and $Version -notmatch '^nightly-[0-9]{8}-[0-9a-f]{12}$') { throw '-Version must look like nightly-YYYYMMDD-<12 character commit>' }
if (-not $From) {
  if (-not $Version) {
    [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
    $releases = Invoke-RestMethod -UseBasicParsing "https://api.github.com/repos/$repo/releases?per_page=100"
    $Version = @($releases | Where-Object { $_.tag_name -match '^nightly-[0-9]{8}-[0-9a-f]{12}$' } |
        Sort-Object { $_.tag_name.Substring(8, 8) }, { ([DateTimeOffset]$_.created_at).UtcTicks } -Descending | ForEach-Object { $_.tag_name })[0]
    if (-not $Version) { throw 'no nightly has been published yet' }
  }
  $From = "https://github.com/$repo/releases/download/$Version"
}
$local = Test-Path -LiteralPath $From -PathType Container
if (-not $local -and $From -notmatch '^https://') { throw '-From must be a directory or an https URL' }

$work = Join-Path ([IO.Path]::GetTempPath()) ("codewhale-nightly-" + [Guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $work | Out-Null
try {
  function Get-NightlyFile([string]$Name) {
    $target = Join-Path $work $Name
    if ($local) { Copy-Item -LiteralPath (Join-Path $From $Name) -Destination $target }
    else { Invoke-WebRequest -UseBasicParsing "$From/$Name" -OutFile $target }
    return $target
  }
  $sums = @{}
  foreach ($line in [IO.File]::ReadAllLines((Get-NightlyFile 'codewhale-artifacts-sha256.txt'))) {
    $digest, $name = $line -split '  ', 2
    $sums[$name] = $digest
  }
  function Assert-Digest([string]$Name, [string]$Path) {
    if (-not $sums[$Name] -or (Get-Digest $Path) -ne $sums[$Name]) { throw "$Name does not match its checksum; nothing was installed" }
  }
  $manifestPath = Get-NightlyFile 'nightly.json'
  Assert-Digest 'nightly.json' $manifestPath
  $manifest = [IO.File]::ReadAllText($manifestPath) | ConvertFrom-Json
  $short = "$($manifest.commit)".Substring(0, 12)
  if ($manifest.schema -ne 'codewhale.nightly/1' -or $manifest.build -ne "$($manifest.version)+$short" -or
    $manifest.build -notmatch '^[0-9]+\.[0-9]+\.[0-9]+-nightly\.[0-9]{8}\+[0-9a-f]{12}$') {
    throw 'nightly.json is not a manifest this installer understands'
  }
  if ($Version -and $Version -ne $manifest.tag) { throw "asked for $Version but the files are $($manifest.tag)" }
  if ($manifest.dry_run -and -not $local) { throw "$($manifest.tag) is a dry run, not a published nightly" }
  $accept = Join-Path $root 'allow-unsigned'
  if ("$($manifest.signature_status)" -notlike 'unsigned*') { throw 'this nightly is signed in a way this installer cannot check; download the current install-nightly.ps1' }
  if (-not $AllowUnsigned -and -not (Test-Path -LiteralPath $accept)) {
    throw "$($manifest.tag) is not signed. Its checksums match, but nothing proves who built it. Add -AllowUnsigned to install it anyway; updates then accept unsigned nightlies too"
  }
  $build = $manifest.build
  $installed = Join-Path $root "versions\$build"
  if ($current -eq $build -and (Test-Path -LiteralPath (Join-Path $installed 'codewhale.exe') -PathType Leaf) -and
    (Test-Path -LiteralPath $launcherPath -PathType Leaf) -and (Test-Path -LiteralPath $managerPath -PathType Leaf)) {
    "Already on the newest nightly: $build"
    return
  }
  $installedManifest = Join-Path $root "versions\$current\nightly.json"
  if ($current -and (Test-Path -LiteralPath $installedManifest)) {
    $installedEpoch = ([IO.File]::ReadAllText($installedManifest) | ConvertFrom-Json).source_date_epoch
    if ($manifest.source_date_epoch -lt $installedEpoch) {
      Write-Warning "$build is older than the installed $current. Installing it anyway; codewhale-nightly rollback returns."
    }
  }
  $binary = Get-NightlyFile $asset
  Assert-Digest $asset $binary
  $manager = Get-NightlyFile 'install-nightly.ps1'
  Assert-Digest 'install-nightly.ps1' $manager
  $reported = "$(& $binary --version)".Trim()
  if ($reported -ne "codewhale $($manifest.version) ($short)") { throw "the binary reports '$reported', not $build; nothing was installed" }

  New-Item -ItemType Directory -Force -Path $installed, $binDir, (Join-Path $root 'home') | Out-Null
  $installedBinary = Join-Path $installed 'codewhale.exe'
  if (-not (Test-Path -LiteralPath $installedBinary -PathType Leaf) -or (Get-Digest $installedBinary) -ne $sums[$asset]) {
    Copy-Item -LiteralPath $binary -Destination $installedBinary -Force
  }
  Copy-Item -LiteralPath $manifestPath -Destination (Join-Path $installed 'nightly.json') -Force
  Copy-Item -LiteralPath $manager -Destination $managerPath -Force
  if ($AllowUnsigned) { Write-Line $accept 'accepted' }
  $launcher = @'
@echo off
setlocal
set "CW_NIGHTLY=%~dp0.."
if /i "%~1"=="update" goto manage
if /i "%~1"=="rollback" goto manage
if /i "%~1"=="uninstall" goto manage
if /i "%~1"=="channel" goto status
set /p CW_BUILD=<"%CW_NIGHTLY%\current.txt"
if defined CODEWHALE_NIGHTLY_HOME (set "CODEWHALE_HOME=%CODEWHALE_NIGHTLY_HOME%") else (set "CODEWHALE_HOME=%CW_NIGHTLY%\home")
"%CW_NIGHTLY%\versions\%CW_BUILD%\codewhale.exe" %* & call exit /b %%ERRORLEVEL%%
:manage
(goto) 2>nul & powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0manage.ps1" %*
:status
(goto) 2>nul & powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0manage.ps1" status
'@
  $launcher = $launcher -replace "`r?`n", "`r`n"
  if (-not (Test-Path -LiteralPath $launcherPath) -or [IO.File]::ReadAllText($launcherPath) -ne $launcher) {
    [IO.File]::WriteAllText($launcherPath, $launcher, $utf8)
  }
  if ($current -and $current -ne $build) { Write-Line $previousFile $current }
  Write-Line $currentFile $build
  $previous = Read-Line $previousFile
  Get-ChildItem -LiteralPath (Join-Path $root 'versions') -Directory | Where-Object { $_.Name -ne $build -and $_.Name -ne $previous } |
    Sort-Object LastWriteTime -Descending | Select-Object -Skip 1 |
    ForEach-Object { try { Remove-Item -LiteralPath $_.FullName -Recurse -Force } catch { Write-Warning "$($_.Exception.Message)" } }
  "Installed $build. Run $(Join-Path $binDir 'codewhale-nightly.cmd'); your stable codewhale is unchanged."
  if (($env:PATH -split ';') -notcontains $binDir) { "Add $binDir to your PATH to use the command by name." }
} finally {
  Remove-Item -LiteralPath $work -Recurse -Force -ErrorAction SilentlyContinue
}
