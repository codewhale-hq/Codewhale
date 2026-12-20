[CmdletBinding()]
param(
    [switch] $AllowUserPathMutation
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

if ([System.Environment]::OSVersion.Platform -ne [System.PlatformID]::Win32NT) {
    throw 'The installer PATH regression only supports Windows.'
}
if (-not $AllowUserPathMutation) {
    throw 'Pass -AllowUserPathMutation to confirm this test may temporarily replace the current-user PATH.'
}

function Get-RawUserPath {
    param(
        [Parameter(Mandatory = $true)]
        [Microsoft.Win32.RegistryKey] $EnvironmentKey
    )

    if (-not (@($EnvironmentKey.GetValueNames()) -contains 'Path')) {
        return $null
    }

    return [string] $EnvironmentKey.GetValue(
        'Path',
        $null,
        [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames
    )
}

function Assert-TestRegistration {
    $marker = Join-Path $installDir '.codewhale-install'
    if ([IO.File]::ReadAllText($marker) -cne 'CodeWhale' -or
        [Microsoft.Win32.Registry]::GetValue("HKEY_CURRENT_USER\$productKey", 'InstallDir', '') -ine $installDir -or
        [Microsoft.Win32.Registry]::GetValue("HKEY_CURRENT_USER\$productKey", 'NoticesDir', '') -ine "$installDir\codewhale-notices" -or
        [Microsoft.Win32.Registry]::GetValue("HKEY_CURRENT_USER\$appsKey", 'DisplayName', '') -ine 'CodeWhale' -or
        [Microsoft.Win32.Registry]::GetValue("HKEY_CURRENT_USER\$appsKey", 'UninstallString', '') -ine ('"{0}\Uninstall.exe"' -f $installDir) -or
        [Microsoft.Win32.Registry]::GetValue("HKEY_CURRENT_USER\$appsKey", 'QuietUninstallString', '') -ine ('"{0}\Uninstall.exe" /S' -f $installDir)) {
        throw 'Test installation no longer owns both registrations.'
    }
}

function Test-RefusedRegistration {
    param([hashtable] $Changes)
    Assert-TestRegistration
    $original = @{}
    $linkHash = (Get-FileHash -LiteralPath $shortcut).Hash
    $pathBefore = Get-RawUserPath $environmentKey
    $keys = @{}
    try {
        foreach ($name in $Changes.Keys) {
            $where = if ($name -in @('InstallDir','NoticesDir')) { $productKey } else { $appsKey }
            $key = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey($where, $true)
            $keys[$name] = $key
            if ($key.GetValueKind($name) -ne [Microsoft.Win32.RegistryValueKind]::String) {
                throw 'Unexpected test registration type.'
            }
            $original[$name] = $key.GetValue($name)
            if ($null -eq $Changes[$name]) { $key.DeleteValue($name) }
            else { $key.SetValue($name, $Changes[$name]) }
        }
        foreach ($file in @($installer,$uninstaller)) {
            $options = if ($file -eq $installer) { "/D=$installDir" } else { "_?=$installDir" }
            $run = Start-Process -FilePath $file -ArgumentList @('/S',$options) -Wait -PassThru
            if ($run.ExitCode -eq 0 -or (Get-FileHash -LiteralPath $shortcut).Hash -cne $linkHash -or
                (Get-RawUserPath $environmentKey) -cne $pathBefore -or
                -not (Test-Path -LiteralPath "$installDir\bin\codewhale.exe") -or
                -not (Test-Path -LiteralPath "$installDir\bin\codew.exe") -or
                [IO.File]::ReadAllText($rootMarker) -cne 'CodeWhale') {
                throw "Conflict changed the installation through $file."
            }
            foreach ($name in $Changes.Keys) {
                if (-not [object]::Equals($keys[$name].GetValue($name), $Changes[$name])) {
                    throw "Refused operation changed $name."
                }
            }
        }
    }
    finally {
        foreach ($name in $keys.Keys) {
            try {
                if ($original.ContainsKey($name) -and [object]::Equals($keys[$name].GetValue($name), $Changes[$name])) {
                    $keys[$name].SetValue($name, $original[$name])
                }
            }
            finally { $keys[$name].Close() }
        }
    }
    Assert-TestRegistration
}

function Remove-TestHostRegistration {
    if (-not $script:hostFixture) { return }
    $key = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey($productKey, $true)
    if ($null -eq $key) { return }
    $empty = $false
    try {
        if ($key.GetValue('CompiledHostDir') -cne $priorBin -or
            $key.GetValue('CompiledHostInstalled') -ne 1) { throw 'Test host no longer owns this registration.' }
        $key.DeleteValue('CompiledHostDir')
        $key.DeleteValue('CompiledHostInstalled')
        $empty = $key.ValueCount -eq 0 -and $key.SubKeyCount -eq 0
    }
    finally { $key.Close() }
    if ($empty) { [Microsoft.Win32.Registry]::CurrentUser.DeleteSubKey($productKey, $false) }
    $script:hostFixture = $false
}

$productKey = 'Software\CodeWhale'
$appsKey = 'Software\Microsoft\Windows\CurrentVersion\Uninstall\CodeWhale'
$script:hostFixture = $false
$repoRoot = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
$testRoot = Join-Path `
    ([System.IO.Path]::GetTempPath()) `
    "codewhale-installer-path-$PID-$([guid]::NewGuid().ToString('N'))"
$stageRoot = Join-Path $testRoot 'source'
$stageInstallerDir = Join-Path $stageRoot 'scripts\installer'
$installDir = Join-Path $testRoot 'installed'
$programsDir = [Environment]::GetFolderPath([Environment+SpecialFolder]::Programs)
$shortcutDir = Join-Path $programsDir 'CodeWhale'
$shortcut = Join-Path $shortcutDir 'CodeWhale.lnk'
if ((Test-Path -LiteralPath $shortcutDir) -or
    (Test-Path -LiteralPath 'HKCU:\Software\CodeWhale') -or
    (Test-Path -LiteralPath 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\CodeWhale')) {
    throw 'Installer regression requires a disposable account without an existing Codewhale installation.'
}
$environmentKey = [Microsoft.Win32.Registry]::CurrentUser.CreateSubKey('Environment')
if ($null -eq $environmentKey) {
    throw 'Could not open or create the current-user Environment registry key.'
}

$originalPathExists = @($environmentKey.GetValueNames()) -contains 'Path'
if ($originalPathExists) {
    $originalPathKind = $environmentKey.GetValueKind('Path')
    if ($originalPathKind -notin @([Microsoft.Win32.RegistryValueKind]::String, [Microsoft.Win32.RegistryValueKind]::ExpandString)) {
        $environmentKey.Close()
        throw 'Installer regression requires a string PATH or no PATH value.'
    }
    $originalPath = Get-RawUserPath -EnvironmentKey $environmentKey
}
else {
    $originalPath = $null
    $originalPathKind = [Microsoft.Win32.RegistryValueKind]::ExpandString
}

try {
    [void] (New-Item -ItemType Directory -Path $stageInstallerDir -Force)
    $noticeFiles = @('LICENSE', 'THIRD_PARTY_NOTICES.md', 'docs/THIRD_PARTY_NOTICES.md')
    [void] (New-Item -ItemType Directory -Path (Join-Path $stageRoot 'docs') -Force)
    foreach ($file in $noticeFiles) {
        Copy-Item -LiteralPath (Join-Path $repoRoot $file) -Destination (Join-Path $stageRoot $file)
    }
    Copy-Item `
        -LiteralPath (Join-Path $PSScriptRoot 'codewhale.nsi') `
        -Destination (Join-Path $stageInstallerDir 'codewhale.nsi')
    Copy-Item `
        -LiteralPath (Join-Path $PSScriptRoot 'update-user-path.ps1') `
        -Destination (Join-Path $stageInstallerDir 'update-user-path.ps1')
    Copy-Item `
        -LiteralPath (Join-Path $PSScriptRoot 'codewhale.bat') `
        -Destination (Join-Path $stageInstallerDir 'codewhale.bat')

    foreach ($binary in @('codewhale.exe', 'codew.exe', 'codewhale-tui.exe')) {
        [System.IO.File]::WriteAllBytes(
            (Join-Path $stageInstallerDir $binary),
            [byte[]] @(0x4d, 0x5a)
        )
    }

    $makensisCandidates = @(
        "${env:ProgramFiles(x86)}\NSIS\makensis.exe",
        "$env:ProgramFiles\NSIS\makensis.exe"
    )
    $makensis = $makensisCandidates |
        Where-Object { Test-Path -LiteralPath $_ -PathType Leaf } |
        Select-Object -First 1
    if ([string]::IsNullOrWhiteSpace($makensis)) {
        throw 'makensis.exe was not found after installing NSIS.'
    }

    Push-Location $stageInstallerDir
    try {
        & $makensis '/DVERSION=0.0.0-test' 'codewhale.nsi'
        if ($LASTEXITCODE -ne 0) {
            throw "makensis.exe exited with code $LASTEXITCODE."
        }
    }
    finally {
        Pop-Location
    }

    $installer = Join-Path $stageInstallerDir 'CodeWhaleSetup.exe'
    if (-not (Test-Path -LiteralPath $installer -PathType Leaf)) {
        throw 'CodeWhaleSetup.exe was not produced.'
    }

    $canaries = [System.Collections.Generic.List[string]]::new()
    $index = 1
    while ((($canaries -join ';').Length) -lt 1800) {
        $canaries.Add(('C:\CWCanary\DevelopmentTool{0:D4}\bin' -f $index))
        $index++
    }
    $seedPath = $canaries -join ';'
    $environmentKey.SetValue('Path', [string[]]@('C:\NotAPathString'), [Microsoft.Win32.RegistryValueKind]::MultiString)
    $unsupported = Start-Process -FilePath $installer -ArgumentList @('/S', "/D=$installDir") -Wait -PassThru
    if ($unsupported.ExitCode -eq 0 -or (Test-Path -LiteralPath $installDir) -or
        (Test-Path -LiteralPath "HKCU:\$productKey") -or (Test-Path -LiteralPath "HKCU:\$appsKey") -or
        $environmentKey.GetValueKind('Path') -ne [Microsoft.Win32.RegistryValueKind]::MultiString) {
        throw 'Unsupported PATH was not refused before publication.'
    }
    $environmentKey.SetValue(
        'Path',
        $seedPath,
        [Microsoft.Win32.RegistryValueKind]::ExpandString
    )

    $installArguments = [System.Collections.Generic.List[string]]::new()
    $installArguments.Add('/S')
    $installArguments.Add("/D=$installDir")
    $collisionDir = Join-Path $testRoot 'collision'
    $collisionDocs = Join-Path $collisionDir 'codewhale-notices'
    [void] (New-Item -ItemType Directory -Path $collisionDocs -Force)
    $collisionFile = Join-Path $collisionDocs 'LICENSE'
    [System.IO.File]::WriteAllText($collisionFile, 'belongs to another project')
    $refused = Start-Process -FilePath $installer -ArgumentList @('/S', "/D=$collisionDir") -Wait -PassThru
    if ($refused.ExitCode -eq 0 -or [System.IO.File]::ReadAllText($collisionFile) -cne 'belongs to another project' -or
        (Test-Path -LiteralPath (Join-Path $collisionDir '.codewhale-install'))) {
        throw 'Installer did not preserve an existing release notice destination.'
    }
    foreach ($leaf in @('codewhale.exe', 'codew.exe', 'codewhale.bat', '.codewhale-install.sha256', 'codewhale-extension-host.exe')) {
        $foreign = Join-Path $testRoot "foreign-$leaf"
        $bin = Join-Path $foreign 'bin'
        [void] (New-Item -ItemType Directory -Path $bin -Force)
        $keep = Join-Path $bin $leaf
        [IO.File]::WriteAllText($keep, 'unrelated')
        $refused = Start-Process -FilePath $installer -ArgumentList @('/S', "/D=$foreign") -Wait -PassThru
        if ($refused.ExitCode -eq 0 -or [IO.File]::ReadAllText($keep) -cne 'unrelated' -or
            (Test-Path -LiteralPath (Join-Path $foreign '.codewhale-install')) -or
            (Get-RawUserPath -EnvironmentKey $environmentKey) -cne $seedPath) {
            throw "Setup did not preserve an unrelated $leaf and the previous PATH."
        }
    }
    $installProcess = Start-Process `
        -FilePath $installer `
        -ArgumentList @($installArguments) `
        -Wait `
        -PassThru
    if ($installProcess.ExitCode -ne 0) {
        throw "CodeWhaleSetup.exe exited with code $($installProcess.ExitCode)."
    }

    $rootMarker = Join-Path $installDir '.codewhale-install'
    Assert-TestRegistration
    $pathReceipt = [Microsoft.Win32.Registry]::GetValue("HKEY_CURRENT_USER\$productKey", 'UserPathReceiptV1', '')
    if (-not $pathReceipt) { throw 'Setup failed to record PATH ownership.' }
    $other = Join-Path $testRoot 'other'
    $refused = Start-Process -FilePath $installer -ArgumentList @('/S', "/D=$other") -Wait -PassThru
    if ($refused.ExitCode -eq 0 -or (Test-Path -LiteralPath (Join-Path $other '.codewhale-install'))) {
        throw 'Setup replaced an active installation in another folder.'
    }
    [void][IO.Directory]::CreateDirectory($other)
    $stale = Join-Path $other 'Uninstall.exe'
    Copy-Item -LiteralPath (Join-Path $installDir 'Uninstall.exe') -Destination $stale
    Copy-Item -LiteralPath $rootMarker -Destination $other
    Copy-Item -LiteralPath (Join-Path $installDir 'update-user-path.ps1') -Destination $other
    $refused = Start-Process -FilePath $stale -ArgumentList @('/S', "_?=$other") -Wait -PassThru
    if ($refused.ExitCode -eq 0 -or -not (Test-Path -LiteralPath $shortcut) -or
        [Microsoft.Win32.Registry]::GetValue('HKEY_CURRENT_USER\Software\CodeWhale', 'InstallDir', '') -ne $installDir) {
        throw 'A stale uninstaller did not preserve the active registration and shortcut.'
    }
    Assert-TestRegistration
    $uninstaller = Join-Path $installDir 'Uninstall.exe'
    $foreignCommand = '"{0}\Uninstall.exe"' -f $other
    Test-RefusedRegistration @{ InstallDir = $null }
    Test-RefusedRegistration @{ InstallDir = ''; UninstallString = $foreignCommand; QuietUninstallString = "$foreignCommand /S" }
    Test-RefusedRegistration @{ InstallDir = ('X' * 2048); UninstallString = $foreignCommand }
    Test-RefusedRegistration @{ UninstallString = $foreignCommand }
    Test-RefusedRegistration @{ QuietUninstallString = "$foreignCommand /S" }
    Test-RefusedRegistration @{ QuietUninstallString = $null }
    Test-RefusedRegistration @{ NoticesDir = $null }
    $markerLock = [IO.File]::Open($rootMarker, [IO.FileMode]::Open, [IO.FileAccess]::Read, [IO.FileShare]::Read)
    try {
        $lockedPath = Get-RawUserPath $environmentKey
        $refused = Start-Process -FilePath $uninstaller -ArgumentList @('/S', "_?=$installDir") -Wait -PassThru
        if ($refused.ExitCode -eq 0 -or (Get-RawUserPath $environmentKey) -cne $lockedPath -or
            -not (Test-Path -LiteralPath $shortcut) -or -not (Test-Path -LiteralPath "$installDir\bin\codewhale.exe")) {
            throw 'A locked marker did not stop cleanup before shared changes.'
        }
        Assert-TestRegistration
    }
    finally { $markerLock.Dispose() }
    $staleLicense = Join-Path $installDir 'codewhale-notices/LICENSE'
    Move-Item -LiteralPath $rootMarker -Destination "$rootMarker.saved"
    try {
        [System.IO.File]::WriteAllText($staleLicense, 'belongs to the replacement directory')
        $refused = Start-Process -FilePath $installer -ArgumentList @($installArguments) -Wait -PassThru
        if ($refused.ExitCode -eq 0 -or [System.IO.File]::ReadAllText($staleLicense) -cne 'belongs to the replacement directory' -or
            (Test-Path -LiteralPath $rootMarker)) {
            throw 'Stale registry ownership allowed the installer to overwrite a replacement directory.'
        }
    } finally {
        Move-Item -LiteralPath "$rootMarker.saved" -Destination $rootMarker
    }
    Assert-TestRegistration
    $partial = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey($productKey, $true)
    try {
        if ($partial.GetValueNames() -contains 'PendingInstallDir') { throw 'Unexpected pending install.' }
        $partial.SetValue('PendingInstallDir', $installDir)
        $partial.DeleteValue('InstallDir')
    }
    finally { $partial.Close() }
    $blocked = Start-Process -FilePath $installer -ArgumentList @('/S', "/D=$other") -Wait -PassThru
    if ($blocked.ExitCode -eq 0) { throw 'Pending setup escaped its root.' }
    $upgrade = Start-Process -FilePath $installer -ArgumentList @($installArguments) -Wait -PassThru
    if ($upgrade.ExitCode -ne 0) { throw 'An upgrade to the owned directory failed.' }
    Assert-TestRegistration
    if ([Microsoft.Win32.Registry]::GetValue("HKEY_CURRENT_USER\$productKey", 'PendingInstallDir', '') -or
        [Microsoft.Win32.Registry]::GetValue("HKEY_CURRENT_USER\$productKey", 'UserPathReceiptV1', '') -cne $pathReceipt) {
        throw 'Setup did not finish the same-root upgrade with its original PATH ownership.'
    }
    foreach ($file in $noticeFiles) {
        $installed = Join-Path (Join-Path $installDir 'codewhale-notices') $file
        if ((Get-FileHash -LiteralPath $installed).Hash -ne (Get-FileHash -LiteralPath (Join-Path $repoRoot $file)).Hash) {
            throw "Installed notice differs from the release source: $file"
        }
    }
    $expectedBin = Join-Path $installDir 'bin'
    $afterInstall = Get-RawUserPath -EnvironmentKey $environmentKey
    if (([string] $afterInstall) -cne "$seedPath;$expectedBin") {
        throw "The installer did not preserve the seeded long PATH exactly. Before=$($seedPath.Length), after=$(([string] $afterInstall).Length)."
    }
    if ($environmentKey.GetValueKind('Path') -ne [Microsoft.Win32.RegistryValueKind]::ExpandString) {
        throw 'The installer changed the user PATH registry value kind.'
    }

    $launcher = Join-Path $expectedBin 'codewhale.bat'
    if (-not (Test-Path -LiteralPath $launcher -PathType Leaf)) {
        throw 'The installer did not install codewhale.bat.'
    }
    $launcherText = [System.IO.File]::ReadAllText($launcher)
    if ($launcherText -notmatch 'where wt') {
        throw 'Installed codewhale.bat does not prefer Windows Terminal.'
    }
    if ($launcherText -notmatch 'codewhale\.exe') {
        throw 'Installed codewhale.bat does not launch codewhale.exe.'
    }
    if (-not (Test-Path -LiteralPath $shortcut -PathType Leaf)) {
        throw 'The installer did not create the Start Menu shortcut.'
    }
    $shell = New-Object -ComObject WScript.Shell
    try {
        $lnk = $shell.CreateShortcut($shortcut)
        $expectedTarget = [System.IO.Path]::GetFullPath($launcher)
        $actualTarget = [System.IO.Path]::GetFullPath($lnk.TargetPath)
        if ($actualTarget -cne $expectedTarget) {
            throw "Start Menu shortcut target was '$($lnk.TargetPath)', expected '$launcher'."
        }
    }
    finally {
        [void] [System.Runtime.InteropServices.Marshal]::ReleaseComObject($shell)
    }

    $uninstaller = Join-Path $installDir 'Uninstall.exe'
    if (-not (Test-Path -LiteralPath $uninstaller -PathType Leaf)) {
        throw 'Uninstall.exe was not produced.'
    }
    Assert-TestRegistration
    $priorBin = Join-Path $testRoot 'prior-install\bin'
    $hostOwner = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Software\CodeWhale', $true)
    if ($null -eq $hostOwner) { throw 'Missing installer registration' }
    try {
        if ($hostOwner.GetValueNames() -contains 'CompiledHostDir' -or $hostOwner.GetValueNames() -contains 'CompiledHostInstalled') {
            throw 'This regression requires a fresh Windows test account.'
        }
        $hostOwner.SetValue('CompiledHostDir', $priorBin)
        $hostOwner.SetValue('CompiledHostInstalled', 1, [Microsoft.Win32.RegistryValueKind]::DWord)
        $script:hostFixture = $true
    } finally {
        $hostOwner.Close()
    }
    $unrelated = @('codewhale.old-keep','codew.old-keep','codewhale-extension-host.exe')
    foreach ($leaf in $unrelated) {
        [IO.File]::WriteAllText((Join-Path $expectedBin $leaf), 'unrelated')
    }
    $lock = [IO.File]::Open($uninstaller, [IO.FileMode]::Open, [IO.FileAccess]::Read, [IO.FileShare]::ReadWrite)
    try {
        [void] (Start-Process -FilePath $uninstaller -ArgumentList '/S' -Wait -PassThru)
        Assert-TestRegistration
        if (-not (Test-Path -LiteralPath $uninstaller) -or (Test-Path -LiteralPath $launcher)) {
            throw 'Locked uninstaller did not preserve a retryable registration after payload removal.'
        }
    }
    finally { $lock.Dispose() }
    $uninstallProcess = Start-Process `
        -FilePath $uninstaller `
        -ArgumentList '/S' `
        -Wait `
        -PassThru
    if ($uninstallProcess.ExitCode -ne 0) {
        throw "Uninstall.exe exited with code $($uninstallProcess.ExitCode)."
    }

    foreach ($leaf in $unrelated) {
        if ([IO.File]::ReadAllText((Join-Path $expectedBin $leaf)) -cne 'unrelated') {
            throw "Uninstall changed an unrelated $leaf."
        }
    }
    if ([Microsoft.Win32.Registry]::GetValue('HKEY_CURRENT_USER\Software\CodeWhale', 'CompiledHostDir', '') -ne $priorBin -or
        [Microsoft.Win32.Registry]::GetValue('HKEY_CURRENT_USER\Software\CodeWhale', 'CompiledHostInstalled', 0) -ne 1) {
        throw 'Uninstall changed the compiled host registration for another folder.'
    }
    $afterUninstall = Get-RawUserPath -EnvironmentKey $environmentKey
    if (([string] $afterUninstall) -cne $seedPath) {
        throw 'Install followed by uninstall did not restore the seeded long PATH exactly.'
    }
    if (Test-Path -LiteralPath (Join-Path $installDir 'codewhale-notices')) {
        throw 'The uninstaller left release notices behind.'
    }
    if (Test-Path -LiteralPath $launcher -PathType Leaf) {
        throw 'Uninstall did not remove codewhale.bat.'
    }
    if (Test-Path -LiteralPath $shortcut -PathType Leaf) {
        throw 'Uninstall did not remove the Start Menu shortcut.'
    }
    if (Test-Path -LiteralPath $shortcutDir) {
        throw 'Uninstall did not remove the Start Menu folder.'
    }

    Remove-TestHostRegistration
    if ((Test-Path -LiteralPath "HKCU:\$productKey") -or (Test-Path -LiteralPath "HKCU:\$appsKey")) {
        throw 'The test would leave registration behind for the next run.'
    }

    $installDir = Join-Path $testRoot 'original-path'
    $uninstaller = Join-Path $installDir 'Uninstall.exe'
    $supplied = 'C:\Keep; "{0}\" ;{1};C:\Other;' -f "$installDir\BIN", "$installDir\bin"
    $environmentKey.SetValue('Path', $supplied, [Microsoft.Win32.RegistryValueKind]::String)
    foreach ($attempt in 1,2) {
        $setup = Start-Process -FilePath $installer -ArgumentList @('/S', "/D=$installDir") -Wait -PassThru
        if ($setup.ExitCode -ne 0) { throw "Install $attempt with user-owned PATH failed." }
        Assert-TestRegistration
        if ([Microsoft.Win32.Registry]::GetValue("HKEY_CURRENT_USER\$productKey", 'UserPathReceiptV1', '')) {
            throw 'Setup claimed a pre-existing PATH entry.'
        }
    }
    $hostFiles = @('codewhale-extension-host.exe','codewhale-extension-host.LICENSES.txt',
        'codewhale-extension-host.relink-source.tar.gz','codewhale-extension-host.release.json')
    foreach ($leaf in $hostFiles) {
        [IO.File]::WriteAllText((Join-Path $stageInstallerDir $leaf), "fixture $leaf")
    }
    $componentTest = @'
!include "Sections.nsh"
!include "codewhale.nsi"
Function .onInit
  SectionGetFlags ${SecInstall} $0
  IntOp $0 $0 & ${SF_SELECTED}
  SectionGetFlags ${SecInstall} $1
  IntOp $1 $1 & ${SF_RO}
  SectionGetFlags ${SecCompiledHost} $2
  IntOp $3 $2 & ${SF_SELECTED}
  ${If} $0 == 0
  ${OrIf} $1 == 0
  ${OrIf} $3 != 0
    SetErrorLevel 2
    Abort
  ${EndIf}
  IntOp $2 $2 | ${SF_SELECTED}
  SectionSetFlags ${SecCompiledHost} $2
FunctionEnd
'@
    [IO.File]::WriteAllText((Join-Path $stageInstallerDir 'component-test.nsi'), $componentTest)
    Push-Location $stageInstallerDir
    try {
        & $makensis '/DVERSION=0.0.0-test' '/DCOMPILED_HOST=1' 'component-test.nsi'
        if ($LASTEXITCODE -ne 0) { throw "Optional host compilation failed with code $LASTEXITCODE." }
    }
    finally { Pop-Location }
    $hostBin = Join-Path $installDir 'bin'
    $interruptedPart = Join-Path $hostBin $hostFiles[0]
    Assert-TestRegistration
    $interrupted = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey($productKey, $true)
    try {
        if ($interrupted.GetValueNames() -match 'CompiledHost' -or (Test-Path -LiteralPath $interruptedPart)) {
            throw 'Unexpected host before interruption test.'
        }
        $interrupted.SetValue('PendingCompiledHostDir', $hostBin)
        Copy-Item -LiteralPath (Join-Path $stageInstallerDir $hostFiles[0]) -Destination $interruptedPart
    }
    finally { $interrupted.Close() }
    $different = "different $($hostFiles[0])"
    [IO.File]::WriteAllText($interruptedPart, $different)
    $blocked = Start-Process -FilePath $installer -ArgumentList @('/S', "/D=$installDir") -Wait -PassThru
    if ($blocked.ExitCode -ne 11 -or
        [IO.File]::ReadAllText($interruptedPart) -cne $different -or
        [Microsoft.Win32.Registry]::GetValue("HKEY_CURRENT_USER\$productKey", 'PendingCompiledHostDir', '') -ine $hostBin -or
        [Microsoft.Win32.Registry]::GetValue("HKEY_CURRENT_USER\$productKey", 'CompiledHostInstalled', 0) -ne 0) {
        throw "Expected a different host to stop at the ownership check with exit 11, got $($blocked.ExitCode)."
    }
    Assert-TestRegistration
    Copy-Item -LiteralPath (Join-Path $stageInstallerDir $hostFiles[0]) -Destination $interruptedPart -Force
    $stageCheck = Join-Path $stageInstallerDir 'host-check'
    [void] (New-Item -ItemType Directory -Path $stageCheck)
    foreach ($leaf in $hostFiles) {
        Copy-Item -LiteralPath (Join-Path $stageInstallerDir $leaf) -Destination $stageCheck
    }
    $systemDir = if ([Environment]::Is64BitOperatingSystem) { 'SysWOW64' } else { 'System32' }
    $shell = Join-Path $env:SystemRoot "$systemDir\WindowsPowerShell\v1.0\powershell.exe"
    & $shell -NoLogo -NoProfile -NonInteractive -ExecutionPolicy Bypass -File (Join-Path $stageInstallerDir 'update-user-path.ps1') -Operation CheckHost -Entry $hostBin -Shortcut $shortcut
    if ($LASTEXITCODE -ne 0) { throw "Windows PowerShell could not verify the staged host, exit $LASTEXITCODE." }
    $resumed = Start-Process -FilePath $installer -ArgumentList @('/S', "/D=$installDir") -Wait -PassThru
    if ($resumed.ExitCode -ne 0) {
        throw "Optional host recovery exited with code $($resumed.ExitCode)."
    }
    if ([Microsoft.Win32.Registry]::GetValue("HKEY_CURRENT_USER\$productKey", 'PendingCompiledHostDir', '')) {
        throw 'Optional host recovery left its pending marker.'
    }
    if ([Microsoft.Win32.Registry]::GetValue("HKEY_CURRENT_USER\$productKey", 'CompiledHostDir', '') -ine $hostBin) {
        throw 'Optional host recovery registered the wrong directory.'
    }
    if ([Microsoft.Win32.Registry]::GetValue("HKEY_CURRENT_USER\$productKey", 'CompiledHostInstalled', 0) -ne 1) {
        throw 'Optional host recovery did not register the installed component.'
    }
    Assert-TestRegistration
    foreach ($leaf in $hostFiles) {
        if ([IO.File]::ReadAllText((Join-Path $hostBin $leaf)) -cne "fixture $leaf") {
            throw "Missing or incorrect host payload $leaf."
        }
    }
    $clean = Start-Process -FilePath $uninstaller -ArgumentList '/S' -Wait -PassThru
    if ($clean.ExitCode -ne 0 -or (Get-RawUserPath $environmentKey) -cne $supplied -or
        $environmentKey.GetValueKind('Path') -ne [Microsoft.Win32.RegistryValueKind]::String -or
        (Test-Path -LiteralPath "HKCU:\$productKey") -or (Test-Path -LiteralPath "HKCU:\$appsKey") -or
        (Test-Path -LiteralPath $shortcutDir)) {
        throw 'Setup did not preserve pre-existing PATH spelling, duplicates, order or type across upgrade and uninstall.'
    }
    foreach ($leaf in $hostFiles) {
        if (Test-Path -LiteralPath (Join-Path $hostBin $leaf)) {
            throw "Uninstall did not remove $leaf."
        }
    }
    Write-Host "Full NSIS installer PATH regression passed with $($seedPath.Length) characters."
}
finally {
    $uninstaller = Join-Path $installDir 'Uninstall.exe'
    if (Test-Path -LiteralPath $uninstaller -PathType Leaf) {
        try {
            [void] (Start-Process -FilePath $uninstaller -ArgumentList '/S' -Wait -PassThru)
        }
        catch {
            Write-Warning "Best-effort test uninstallation failed: $_"
        }
    }

    try { Remove-TestHostRegistration } catch { Write-Warning "Host fixture cleanup failed: $_" }

    if ($originalPathExists) {
        $environmentKey.SetValue('Path', $originalPath, $originalPathKind)
    }
    else {
        $environmentKey.DeleteValue('Path', $false)
    }
    $environmentKey.Close()

    if ((Test-Path -LiteralPath "HKCU:\$productKey") -or (Test-Path -LiteralPath "HKCU:\$appsKey") -or
        (Test-Path -LiteralPath $shortcutDir)) {
        Write-Warning "Registration remains after cleanup. Preserving the installer fixture at $testRoot."
    }
    elseif (Test-Path -LiteralPath $testRoot) {
        Remove-Item -LiteralPath $testRoot -Recurse -Force -ErrorAction SilentlyContinue
    }
}
