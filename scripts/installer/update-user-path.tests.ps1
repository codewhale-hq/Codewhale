$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

. "$PSScriptRoot\update-user-path.ps1"

function Assert-Equal {
    param(
        [AllowNull()]
        $Expected,

        [AllowNull()]
        $Actual,

        [Parameter(Mandatory = $true)]
        [string] $Because
    )

    if (-not [object]::Equals($Expected, $Actual)) {
        throw "$Because`nExpected: <$Expected>`nActual:   <$Actual>"
    }
}

$entry = 'C:\CodeWhalePathTest\bin'
$longPath = ((1..80) | ForEach-Object { 'C:\CWCanary\DevelopmentTool{0:D4}\bin' -f $_ }) -join ';'
if ($longPath.Length -le 1800) {
    throw "The long-PATH fixture is too short: $($longPath.Length)."
}

$addedToEmpty = Get-UpdatedUserPath `
    -Current '' `
    -RequestedOperation Add `
    -RequestedEntry $entry
Assert-Equal $entry $addedToEmpty 'Adding to a missing or empty PATH must create only the requested entry.'

$added = Get-UpdatedUserPath `
    -Current $longPath `
    -RequestedOperation Add `
    -RequestedEntry $entry
Assert-Equal "$longPath;$entry" $added 'Adding to a long PATH must preserve every existing character.'

$expanded = '%USERPROFILE%\bin;C:\Tools'
$expandedAdded = Get-UpdatedUserPath `
    -Current $expanded `
    -RequestedOperation Add `
    -RequestedEntry $entry
Assert-Equal "$expanded;$entry" $expandedAdded 'Expandable variable references must remain unexpanded.'

$alreadyPresent = "$longPath;$($entry.ToUpperInvariant())\"
$unchanged = Get-UpdatedUserPath `
    -Current $alreadyPresent `
    -RequestedOperation Add `
    -RequestedEntry $entry
Assert-Equal $alreadyPresent $unchanged 'Adding must be idempotent across case and a trailing slash.'

$substringPath = 'C:\CodeWhalePathTest\bin-tools;C:\Other'
$substringAdded = Get-UpdatedUserPath `
    -Current $substringPath `
    -RequestedOperation Add `
    -RequestedEntry $entry
Assert-Equal "$substringPath;$entry" $substringAdded 'A substring must not count as an exact PATH entry.'

$trailingDelimiter = 'C:\One;C:\Two;'
$trailingAdded = Get-UpdatedUserPath `
    -Current $trailingDelimiter `
    -RequestedOperation Add `
    -RequestedEntry $entry
Assert-Equal "$trailingDelimiter$entry;" $trailingAdded 'Adding must preserve the existing trailing delimiter.'

$removalSource = "C:\Before;$entry;C:\After"
$removed = Get-UpdatedUserPath `
    -Current $removalSource `
    -RequestedOperation Remove `
    -RequestedEntry $entry
Assert-Equal 'C:\Before;C:\After' $removed 'Removing must delete only the exact CodeWhale entry.'

$duplicateSource = "$entry;C:\Keep;$($entry.ToUpperInvariant())\"
$duplicatesRemoved = Get-UpdatedUserPath `
    -Current $duplicateSource `
    -RequestedOperation Remove `
    -RequestedEntry $entry
Assert-Equal $duplicateSource $duplicatesRemoved 'Ambiguous duplicates must remain unchanged.'

$unrelated = 'C:\One;C:\CodeWhalePathTest\bin-tools;C:\Two'
$unrelatedResult = Get-UpdatedUserPath `
    -Current $unrelated `
    -RequestedOperation Remove `
    -RequestedEntry $entry
Assert-Equal $unrelated $unrelatedResult 'Removing an absent entry must leave the PATH byte-for-byte unchanged.'

if ([System.Environment]::OSVersion.Platform -eq [System.PlatformID]::Win32NT) {
    $testKeyPath = "Software\CodeWhale-PathTest-$PID-$([guid]::NewGuid().ToString('N'))"
    if (Test-Path -LiteralPath "HKCU:\$testKeyPath") { throw 'The disposable test key already exists.' }
    $testKey = [Microsoft.Win32.Registry]::CurrentUser.CreateSubKey($testKeyPath)
    if ($null -eq $testKey) {
        throw 'Could not create the isolated registry test key.'
    }

    try {
        $testKey.SetValue('Path', $longPath, [Microsoft.Win32.RegistryValueKind]::ExpandString)
        $changed = Set-RegistryPathEntry `
            -RegistryKey $testKey -OwnerKey $testKey `
            -RequestedOperation Add `
            -RequestedEntry $entry
        Assert-Equal $true $changed 'The registry helper must report a long PATH update.'

        $raw = [string] $testKey.GetValue(
            'Path',
            $null,
            [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames
        )
        Assert-Equal "$longPath;$entry" $raw 'The registry helper must not truncate a long PATH.'
        Assert-Equal `
            ([Microsoft.Win32.RegistryValueKind]::ExpandString) `
            ($testKey.GetValueKind('Path')) `
            'The registry helper must preserve REG_EXPAND_SZ.'

        $changedAgain = Set-RegistryPathEntry `
            -RegistryKey $testKey -OwnerKey $testKey `
            -RequestedOperation Add `
            -RequestedEntry $entry
        Assert-Equal $false $changedAgain 'A repeated install must not rewrite the registry value.'

        $removedFromRegistry = Set-RegistryPathEntry `
            -RegistryKey $testKey -OwnerKey $testKey `
            -RequestedOperation Remove `
            -RequestedEntry $entry
        Assert-Equal $true $removedFromRegistry 'The registry helper must remove the installed entry.'

        $restored = [string] $testKey.GetValue(
            'Path',
            $null,
            [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames
        )
        Assert-Equal $longPath $restored 'Install followed by uninstall must restore the long PATH exactly.'

        $testKey.SetValue('Path', 'C:\Plain', [Microsoft.Win32.RegistryValueKind]::String)
        [void] (Set-RegistryPathEntry `
            -RegistryKey $testKey -OwnerKey $testKey `
            -RequestedOperation Add `
            -RequestedEntry $entry)
        Assert-Equal `
            ([Microsoft.Win32.RegistryValueKind]::String) `
            ($testKey.GetValueKind('Path')) `
            'The registry helper must preserve REG_SZ.'

        $testKey.DeleteValue('Path')
        $missingRemoval = Set-RegistryPathEntry `
            -RegistryKey $testKey -OwnerKey $testKey `
            -RequestedOperation Remove `
            -RequestedEntry $entry
        Assert-Equal $false $missingRemoval 'Removing from a missing PATH must be a no-op.'
        Assert-Equal `
            $false `
            (@($testKey.GetValueNames()) -contains 'Path') `
            'A no-op uninstall must not create a missing PATH value.'

        $rawKind = [Microsoft.Win32.RegistryValueKind]::String
        $expandKind = [Microsoft.Win32.RegistryValueKind]::ExpandString
        $rawRead = [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames
        $receipt = 'UserPathReceiptV1'
        $quoted = 'C:\Before; "C:\CODEWHALEPATHTEST\BIN\" ;C:\After'
        $settings = @{ RegistryKey = $testKey; OwnerKey = $testKey; RequestedEntry = $entry }
        foreach ($kind in @($rawKind, $expandKind)) {
            foreach ($before in @('', $quoted, $duplicateSource, $trailingDelimiter, $entry, $expanded, $substringPath)) {
                $testKey.SetValue('Path', $before, $kind)
                $shouldAdd = $before -cnotin @($quoted,$duplicateSource,$entry)
                Assert-Equal $shouldAdd (Set-RegistryPathEntry @settings -RequestedOperation Add) 'Only new entries belong to setup.'
                $first = $testKey.GetValue($receipt)
                Assert-Equal $shouldAdd ($null -ne $first) 'Setup must track only entries it added.'
                Assert-Equal $false (Set-RegistryPathEntry @settings -RequestedOperation Add) 'Upgrade cannot take ownership of a user entry.'
                Assert-Equal $first ($testKey.GetValue($receipt)) 'Upgrade changed ownership.'
                Assert-Equal $shouldAdd (Set-RegistryPathEntry @settings -RequestedOperation Remove) 'Wrong removal decision.'
                Assert-Equal $before ($testKey.GetValue('Path', $null, $rawRead)) 'PATH spelling and order must round trip.'
                Assert-Equal $kind ($testKey.GetValueKind('Path')) 'PATH type must round trip.'
                Assert-Equal $null ($testKey.GetValue($receipt)) 'Uninstall must retire the receipt.'
            }
        }

        $testKey.DeleteValue('Path')
        Assert-Equal $true (Set-RegistryPathEntry @settings -RequestedOperation Add) 'Setup did not create PATH.'
        Assert-Equal $true (Set-RegistryPathEntry @settings -RequestedOperation Remove) 'Setup did not undo creation.'
        Assert-Equal $false ($testKey.GetValueNames() -contains 'Path') 'Restore absence, not an empty string.'

        foreach ($later in @("$entry;C:\User", "C:\Keep;$entry;$entry", $quoted, 'C:\Replaced')) {
            $testKey.SetValue('Path', 'C:\Keep', $rawKind)
            [void] (Set-RegistryPathEntry @settings -RequestedOperation Add)
            $testKey.SetValue('Path', $later, $rawKind)
            Assert-Equal $false (Set-RegistryPathEntry @settings -RequestedOperation Remove) 'Edited PATH was claimed.'
            Assert-Equal $later ($testKey.GetValue('Path')) 'Uninstall changed a later edit.'
            Assert-Equal $null ($testKey.GetValue($receipt)) 'Stale receipt survived uninstall.'
        }

        $testKey.SetValue('Path', $entry, $rawKind)
        Assert-Equal $false (Set-RegistryPathEntry @settings -RequestedOperation Remove) 'A legacy installation has no PATH proof.'
        $testKey.SetValue($receipt, 'invalid')
        Assert-Equal $false (Set-RegistryPathEntry @settings -RequestedOperation Remove) 'Invalid receipt authorized removal.'
        Assert-Equal $entry ($testKey.GetValue('Path')) 'Legacy entry was removed.'
        $testKey.SetValue('Path', 'C:\Keep', $rawKind)
        [void] (Set-RegistryPathEntry @settings -RequestedOperation Add)
        $testKey.SetValue('Path', "C:\Keep;$entry", $expandKind)
        Assert-Equal $false (Set-RegistryPathEntry @settings -RequestedOperation Remove) 'A PATH type change must be preserved.'
        Assert-Equal $expandKind ($testKey.GetValueKind('Path')) 'PATH type reverted despite an edit.'
        $testKey.SetValue('Path', [string[]]@('C:\Unexpected'), [Microsoft.Win32.RegistryValueKind]::MultiString)
        Assert-Equal $false (Set-RegistryPathEntry @settings -RequestedOperation Remove) 'An unowned non-string PATH must remain untouched.'
        $refused = $false
        try { [void] (Set-RegistryPathEntry @settings -RequestedOperation Add) } catch { $refused = $true }
        Assert-Equal $true $refused 'Setup must refuse unsupported PATH values.'

        $testKey.SetValue('Path', 'C:\Keep', $rawKind)
        $changedDuringRead = $false
        try { Assert-PathSnapshot $testKey $testKey $null $true $rawKind 'C:\Older' } catch { $changedDuringRead = $true }
        Assert-Equal $true $changedDuringRead 'Concurrent raw PATH edits must stop publication.'
        [void] (Set-RegistryPathEntry @settings -RequestedOperation Add)
        $testKey.DeleteValue('Path')
        Assert-Equal $false (Set-RegistryPathEntry @settings -RequestedOperation Remove) 'PATH removed after setup must stay absent.'
        Assert-Equal $null ($testKey.GetValue($receipt)) 'Deleted PATH kept an ownership claim.'

        $variable = 'CW_PATH_FIXTURE_' + [guid]::NewGuid().ToString('N')
        $initial = "%$variable%\bin"
        try {
            [Environment]::SetEnvironmentVariable($variable, 'C:\Elsewhere', 'Process')
            $testKey.SetValue('Path', $initial, $expandKind)
            Assert-Equal $true (Set-RegistryPathEntry @settings -RequestedOperation Add) 'Missing entry was not installed.'
            [Environment]::SetEnvironmentVariable($variable, 'C:\CodeWhalePathTest', 'Process')
            Assert-Equal $false (Set-RegistryPathEntry @settings -RequestedOperation Remove) 'Newly ambiguous expansion changed PATH.'
            Assert-Equal "$initial;$entry" ($testKey.GetValue('Path', $null, $rawRead)) 'Expanded entries must retain raw spelling.'
            Assert-Equal $null ($testKey.GetValue($receipt)) 'Ambiguous removal left stale ownership.'
            $testKey.SetValue('Path', $initial, $expandKind)
            Assert-Equal $false (Set-RegistryPathEntry @settings -RequestedOperation Add) 'Existing expanded path must not be claimed.'
            $testKey.SetValue('Path', $initial, $rawKind)
            Assert-Equal $true (Set-RegistryPathEntry @settings -RequestedOperation Add) 'REG_SZ percent text is literal.'
            Assert-Equal $true (Set-RegistryPathEntry @settings -RequestedOperation Remove) 'Owned suffix was not removed.'
            Assert-Equal $initial ($testKey.GetValue('Path', $null, $rawRead)) 'REG_SZ percent text was expanded.'
        }
        finally {
            [Environment]::SetEnvironmentVariable($variable, $null, 'Process')
            $testKey.DeleteValue('Path', $false)
        }

        function Assert-Refused {
            param([scriptblock] $Action, [string] $Because)
            try { & $Action } catch { return }
            throw $Because
        }

        $folder = Join-Path ([IO.Path]::GetTempPath()) ('cw-host-test-' + [guid]::NewGuid().ToString('N'))
        $bin = Join-Path $folder 'bin'
        $link = Join-Path $folder 'CodeWhale.lnk'
        [void] (New-Item -ItemType Directory -Path $folder)
        try {
            [void] (New-Item -ItemType Directory -Path $bin)
            $testKey.SetValue('PendingInstallDir', $folder)
            Assert-InstallOwner $testKey $null $bin $link $true
            $testKey.DeleteValue('PendingInstallDir')
            Assert-HostOwner $testKey $bin
            $payload = Join-Path $bin 'codewhale-extension-host.exe'
            [IO.File]::WriteAllText($payload, 'unrelated')
            Assert-Refused { Assert-HostOwner $testKey $bin } 'Unregistered host collision accepted.'
            $testKey.SetValue('PendingCompiledHostDir', $bin)
            $package = Join-Path $folder 'package'
            [void] (New-Item -ItemType Directory -Path $package)
            $expected = Join-Path $package 'codewhale-extension-host.exe'
            [IO.File]::WriteAllText($expected, 'unrelated')
            Assert-Refused { Assert-HostOwner $testKey $bin $package } 'Unregistered folder accepted for recovery.'
            $testKey.SetValue('InstallDir', $folder)
            Assert-Refused { Assert-HostOwner $testKey $bin } 'Missing package path accepted for interrupted recovery.'
            Assert-HostOwner $testKey $bin $package
            $testKey.SetValue('PendingCompiledHostDir', 'C:\Other\bin')
            Assert-Refused { Assert-HostOwner $testKey $bin $package } 'A different host recovery folder was accepted.'
            $testKey.SetValue('PendingCompiledHostDir', $bin)
            [IO.File]::WriteAllText($expected, 'changed')
            Assert-Refused { Assert-HostOwner $testKey $bin $package } 'A different package was allowed to resume.'
            [IO.File]::WriteAllText($expected, 'unrelated')
            $testKey.SetValue('CompiledHostDir', $bin)
            Assert-HostOwner $testKey $bin $package
            $testKey.DeleteValue('CompiledHostDir')
            $testKey.DeleteValue('PendingCompiledHostDir')
            $testKey.DeleteValue('InstallDir')
            $testKey.SetValue('CompiledHostInstalled', 1, [Microsoft.Win32.RegistryValueKind]::DWord)
            Assert-Refused { Assert-HostOwner $testKey $bin } 'Legacy flag authorized overwrite.'
            $testKey.SetValue('CompiledHostDir', 'C:\Other\bin')
            Assert-Refused { Assert-HostOwner $testKey $bin } 'Another host was claimed.'
            Assert-InstallOwner $testKey $null $bin $link $true
            $testKey.SetValue('CompiledHostDir', $bin)
            Assert-HostOwner $testKey $bin
            Assert-Refused { Assert-InstallOwner $testKey $null $bin $link $true } 'Same-root host residue was claimed.'
            $testKey.SetValue('InstallDir', $folder)
            $testKey.SetValue('DisplayName', 'CodeWhale')
            $testKey.SetValue('UninstallString', ('"{0}\Uninstall.exe"' -f $folder))
            $testKey.SetValue('QuietUninstallString', ('"{0}\Uninstall.exe" /S' -f $folder))
            Assert-Refused { Assert-InstallOwner $testKey $testKey $bin $link $true } 'Unmarked legacy installation accepted.'
            [IO.File]::WriteAllText((Join-Path $folder '.codewhale-install'), 'CodeWhale')
            $testKey.SetValue('NoticesDir', (Join-Path $folder 'codewhale-notices'))
            Assert-InstallOwner $testKey $testKey $bin $link $false
            $testKey.SetValue('PendingInstallDir', $folder)
            $testKey.DeleteValue('InstallDir')
            Assert-InstallOwner $testKey $null $bin $link $true
            Assert-Refused { Assert-InstallOwner $testKey $testKey $bin $link $false } 'Incomplete install authorized cleanup.'
            $testKey.SetValue('UninstallString', '"C:\Other\Uninstall.exe"')
            Assert-Refused { Assert-InstallOwner $testKey $testKey $bin $link $true } 'Pending setup overrode conflicting evidence.'
            $testKey.SetValue('PendingInstallDir', 'C:\Other')
            Assert-Refused { Assert-InstallOwner $testKey $null $bin $link $true } 'Wrong-root continuation accepted.'
        }
        finally { Remove-Item -LiteralPath $folder -Recurse -Force }
    }
    finally {
        $testKey.Close()
        [Microsoft.Win32.Registry]::CurrentUser.DeleteSubKey($testKeyPath, $false)
    }
    if (Test-Path -LiteralPath "HKCU:\$testKeyPath") { throw 'Disposable PATH key remains.' }
}

Write-Host 'Windows installer PATH helper tests passed.'
