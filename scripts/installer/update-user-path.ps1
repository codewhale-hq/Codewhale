[CmdletBinding()]
param(
    [ValidateSet('CheckInstall', 'CheckHost', 'CheckRemove', 'Add', 'Remove')]
    [string] $Operation,

    [string] $Entry,

    [string] $Shortcut
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

function Get-NormalizedPathEntry {
    param(
        [AllowNull()]
        [AllowEmptyString()]
        [string] $Value
    )

    if ($null -eq $Value) {
        return ''
    }

    $normalized = $Value.Trim()
    if (
        $normalized.Length -ge 2 -and
        $normalized[0] -eq '"' -and
        $normalized[$normalized.Length - 1] -eq '"'
    ) {
        $normalized = $normalized.Substring(1, $normalized.Length - 2).Trim()
    }

    return $normalized.Replace('/', '\').TrimEnd([char[]] @('\', '/'))
}

function Test-PathEntryEqual {
    param(
        [AllowNull()]
        [AllowEmptyString()]
        [string] $Left,

        [AllowNull()]
        [AllowEmptyString()]
        [string] $Right
    )

    $normalizedLeft = Get-NormalizedPathEntry -Value $Left
    $normalizedRight = Get-NormalizedPathEntry -Value $Right

    if ($normalizedLeft.Length -eq 0 -or $normalizedRight.Length -eq 0) {
        return $false
    }

    return [string]::Equals(
        $normalizedLeft,
        $normalizedRight,
        [System.StringComparison]::OrdinalIgnoreCase
    )
}

function Get-UpdatedUserPath {
    param(
        [AllowNull()]
        [AllowEmptyString()]
        [string] $Current,

        [Parameter(Mandatory = $true)]
        [ValidateSet('Add', 'Remove')]
        [string] $RequestedOperation,

        [Parameter(Mandatory = $true)]
        [string] $RequestedEntry,

        [switch] $ExpandVariables
    )

    if ([string]::IsNullOrWhiteSpace((Get-NormalizedPathEntry -Value $RequestedEntry))) {
        throw 'The PATH entry must not be empty.'
    }

    if ($null -eq $Current) {
        $Current = ''
    }

    $parts = $Current.Split([char[]] @(';'), [System.StringSplitOptions]::None)
    $equivalent = 0
    $remaining = New-Object 'System.Collections.Generic.List[string]'
    foreach ($part in $parts) {
        $candidate = if ($ExpandVariables) { [Environment]::ExpandEnvironmentVariables($part) } else { $part }
        if (Test-PathEntryEqual -Left $candidate -Right $RequestedEntry) {
            $equivalent++
        }
        else { [void] $remaining.Add($part) }
    }

    if ($RequestedOperation -eq 'Add') {
        if ($equivalent -gt 0) {
            return $Current
        }
        if ($Current.Length -eq 0) {
            return $RequestedEntry
        }
        if ($Current.EndsWith(';')) {
            return "$Current$RequestedEntry;"
        }
        return "$Current;$RequestedEntry"
    }

    if ($equivalent -ne 1) {
        return $Current
    }

    return [string]::Join(';', $remaining)
}

function Get-PathReceipt {
    param([string] $Value, [string] $Kind, [string] $Directory, [bool] $Existed)
    $Directory = $Directory.ToUpperInvariant()
    $data = [Text.Encoding]::Unicode.GetBytes("$Existed|$Kind|$Directory|$Value")
    $hash = [Security.Cryptography.SHA256]::Create()
    try {
        return [Convert]::ToBase64String($hash.ComputeHash($data))
    }
    finally {
        $hash.Dispose()
    }
}

function Test-SupportedPathKind {
    param([Microsoft.Win32.RegistryValueKind] $Kind)
    return $Kind -in @([Microsoft.Win32.RegistryValueKind]::String, [Microsoft.Win32.RegistryValueKind]::ExpandString)
}

function Assert-PathSnapshot {
    param($Key, $OwnerKey, $Receipt, [bool] $Exists, $Kind, [string] $Value)
    $raw = [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames
    if (-not [object]::Equals($OwnerKey.GetValue('UserPathReceiptV1', $null, $raw), $Receipt) -or
        ($Key.GetValueNames() -contains 'Path') -ne $Exists -or
        ($Exists -and ($Key.GetValueKind('Path') -ne $Kind -or
            -not [string]::Equals($Key.GetValue('Path', $null, $raw), $Value, [StringComparison]::Ordinal)))) {
        throw 'The user PATH or installation receipt changed. Try again.'
    }
}

function Set-RegistryPathEntry {
    param(
        [Parameter(Mandatory = $true)]
        [Microsoft.Win32.RegistryKey] $RegistryKey,

        [Parameter(Mandatory = $true)]
        [Microsoft.Win32.RegistryKey] $OwnerKey,

        [Parameter(Mandatory = $true)]
        [ValidateSet('Add', 'Remove')]
        [string] $RequestedOperation,

        [Parameter(Mandatory = $true)]
        [string] $RequestedEntry
    )

    $receiptName = 'UserPathReceiptV1'
    $receipt = $OwnerKey.GetValue($receiptName, $null, [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames)
    if ($RequestedOperation -eq 'Remove' -and $null -eq $receipt) {
        return $false
    }
    $pathExists = @($RegistryKey.GetValueNames()) -contains 'Path'
    if ($pathExists) {
        $valueKind = $RegistryKey.GetValueKind('Path')
        if (-not (Test-SupportedPathKind $valueKind)) {
            if ($RequestedOperation -eq 'Remove') {
                $OwnerKey.DeleteValue($receiptName, $false)
                Write-Warning 'The user PATH type changed. Leaving it intact.'
                return $false
            }
            throw "The user PATH has unsupported registry type '$valueKind'."
        }

        $current = [string] $RegistryKey.GetValue(
            'Path',
            $null,
            [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames
        )
        if ($null -eq $current) {
            $current = ''
        }
    }
    else {
        $current = ''
        $valueKind = [Microsoft.Win32.RegistryValueKind]::ExpandString
    }

    $created = $pathExists -and $receipt -is [string] -and
        $receipt -ceq (Get-PathReceipt $current $valueKind $RequestedEntry $false)
    $owned = $created -or ($pathExists -and $receipt -is [string] -and
        $receipt -ceq (Get-PathReceipt $current $valueKind $RequestedEntry $true))
    Assert-PathSnapshot $RegistryKey $OwnerKey $receipt $pathExists $valueKind $current
    if ($null -ne $receipt -and -not $owned) {
        $OwnerKey.DeleteValue($receiptName)
        $receipt = $null
        Write-Warning 'User PATH has changed. Its existing entries will be preserved.'
    }

    if ($RequestedOperation -eq 'Remove' -and -not $owned) {
        return $false
    }
    $expand = $valueKind -eq [Microsoft.Win32.RegistryValueKind]::ExpandString
    $updated = Get-UpdatedUserPath -Current $current -RequestedOperation $RequestedOperation -RequestedEntry $RequestedEntry -ExpandVariables:$expand
    if ([string]::Equals($current, $updated, [System.StringComparison]::Ordinal)) {
        if ($RequestedOperation -eq 'Remove') {
            Assert-PathSnapshot $RegistryKey $OwnerKey $receipt $pathExists $valueKind $current
            $OwnerKey.DeleteValue($receiptName)
            Write-Warning 'User PATH now contains ambiguous entries. Leaving them intact.'
        }
        return $false
    }

    if ($RequestedOperation -eq 'Add') {
        $next = Get-PathReceipt $updated $valueKind $RequestedEntry $pathExists
        Assert-PathSnapshot $RegistryKey $OwnerKey $receipt $pathExists $valueKind $current
        $OwnerKey.SetValue($receiptName, $next, [Microsoft.Win32.RegistryValueKind]::String)
        try {
            Assert-PathSnapshot $RegistryKey $OwnerKey $next $pathExists $valueKind $current
            $RegistryKey.SetValue('Path', $updated, $valueKind)
        }
        catch {
            if ($OwnerKey.GetValue($receiptName) -ceq $next) { $OwnerKey.DeleteValue($receiptName, $false) }
            throw
        }
    }
    else {
        Assert-PathSnapshot $RegistryKey $OwnerKey $receipt $pathExists $valueKind $current
        if ($created -and $updated.Length -eq 0) {
            $RegistryKey.DeleteValue('Path')
        }
        else {
            $RegistryKey.SetValue('Path', $updated, $valueKind)
        }
        $OwnerKey.DeleteValue($receiptName)
    }
    return $true
}

function Assert-RegistrationValue {
    param($Key, [string] $Name, [string] $Expected, [bool] $MayBeMissing = $false)
    if ($MayBeMissing -and ($null -eq $Key -or $Key.GetValueNames() -notcontains $Name)) { return }
    if ($Key.GetValueKind($Name) -ne [Microsoft.Win32.RegistryValueKind]::String -or
        -not [string]::Equals($Key.GetValue($Name), $Expected, [StringComparison]::OrdinalIgnoreCase)) {
        throw "Cannot verify Codewhale installation ownership for $Name."
    }
}

function Get-HostFileDigest {
    param([string] $Path)
    $stream = [IO.File]::OpenRead($Path)
    try {
        $hash = [Security.Cryptography.SHA256]::Create()
        try {
            return [Convert]::ToBase64String($hash.ComputeHash($stream))
        }
        finally { $hash.Dispose() }
    }
    finally { $stream.Dispose() }
}

function Assert-HostOwner {
    param($Product, [string] $Bin, [string] $Package)
    $pending = $null -ne $Product -and $Product.GetValueNames() -contains 'PendingCompiledHostDir'
    if ($pending) {
        Assert-RegistrationValue $Product 'PendingCompiledHostDir' $Bin
        Assert-RegistrationValue $Product 'InstallDir' (Split-Path -Parent $Bin)
    }
    $files = @('codewhale-extension-host.exe','codewhale-extension-host.LICENSES.txt',
        'codewhale-extension-host.relink-source.tar.gz','codewhale-extension-host.release.json')
    $collision = $false
    foreach ($name in $files) {
        $destination = Join-Path $Bin $name
        if (Test-Path -LiteralPath $destination -ErrorAction Stop) {
            $collision = $true
            if ($pending -and $Product.GetValueNames() -notcontains 'CompiledHostInstalled') {
                if (-not [IO.Path]::IsPathRooted($Package)) {
                    throw 'The installer did not stage the plugin host for comparison.'
                }
                $packaged = Join-Path $Package $name
                if (-not (Test-Path -LiteralPath $packaged -PathType Leaf) -or
                    -not (Test-Path -LiteralPath $destination -PathType Leaf) -or
                    ([IO.File]::GetAttributes($destination) -band [IO.FileAttributes]::ReparsePoint) -or
                    ([IO.File]::GetAttributes($packaged) -band [IO.FileAttributes]::ReparsePoint) -or
                    (Get-HostFileDigest $destination) -cne (Get-HostFileDigest $packaged)) {
                    throw 'Interrupted plugin host files differ from this installer. Preserve them for review.'
                }
            }
        }
    }
    if ($null -ne $Product -and ($Product.GetValueNames() -contains 'CompiledHostInstalled' -or
        $Product.GetValueNames() -contains 'CompiledHostDir')) {
        Assert-RegistrationValue $Product 'CompiledHostDir' $Bin
        if ($pending -and $Product.GetValueNames() -notcontains 'CompiledHostInstalled') { return }
        if ($Product.GetValueKind('CompiledHostInstalled') -ne [Microsoft.Win32.RegistryValueKind]::DWord -or
            $Product.GetValue('CompiledHostInstalled') -ne 1) {
            throw 'Cannot verify the optional host registration.'
        }
    }
    elseif ($collision -and -not $pending) {
        throw 'Cannot replace an unregistered optional host.'
    }
}

function Assert-InstallOwner {
    param($Product, $Apps, [string] $Bin, [string] $Link, [bool] $AllowFresh)
    if (-not [IO.Path]::IsPathRooted($Bin) -or $Bin.Contains(';') -or
        (Split-Path -Leaf $Bin) -ine 'bin' -or -not [IO.Path]::IsPathRooted($Link)) {
        throw 'Invalid Codewhale installation or shortcut path.'
    }
    $root = Split-Path -Parent $Bin
    $hasLink = Test-Path -LiteralPath $Link -ErrorAction Stop
    if ($AllowFresh -and $null -eq $Apps -and -not $hasLink) {
        if ($null -eq $Product) { return }
        if ($Product.GetValueNames() -contains 'PendingInstallDir') {
            Assert-RegistrationValue $Product 'PendingInstallDir' $root
        }
        $otherValues = @($Product.GetValueNames() | Where-Object { $_ -notin @('CompiledHostDir','CompiledHostInstalled','PendingInstallDir') })
        if ($otherValues.Count -eq 0 -and $Product.SubKeyCount -eq 0 -and
            $Product.GetValue('CompiledHostDir') -ine $Bin) { return }
    }
    if ($null -eq $Product -or [IO.File]::ReadAllText((Join-Path $root '.codewhale-install')) -cne 'CodeWhale') {
        throw 'Cannot verify the Codewhale installation marker and registration.'
    }
    $pending = $Product.GetValueNames() -contains 'PendingInstallDir'
    if ($pending) { Assert-RegistrationValue $Product 'PendingInstallDir' $root }
    $resume = $AllowFresh -and $pending
    if ($null -eq $Apps -and -not $resume) { throw 'Cannot verify the Apps registration.' }
    Assert-RegistrationValue $Product 'InstallDir' $root $resume
    Assert-RegistrationValue $Product 'NoticesDir' (Join-Path $root 'codewhale-notices') $resume
    Assert-RegistrationValue $Apps 'DisplayName' 'CodeWhale' $resume
    Assert-RegistrationValue $Apps 'UninstallString' ('"{0}\Uninstall.exe"' -f $root) $resume
    Assert-RegistrationValue $Apps 'QuietUninstallString' ('"{0}\Uninstall.exe" /S' -f $root) $resume
    if ($hasLink) {
        $shell = New-Object -ComObject WScript.Shell
        try {
            $target = $shell.CreateShortcut($Link).TargetPath
            if (-not [string]::Equals($target, (Join-Path $Bin 'codewhale.bat'), [StringComparison]::OrdinalIgnoreCase)) {
                throw 'The Codewhale shortcut belongs to a different installation.'
            }
        }
        finally {
            [void] [Runtime.InteropServices.Marshal]::ReleaseComObject($shell)
        }
    }
}

if ($MyInvocation.InvocationName -ne '.') {
    if ([Environment]::OSVersion.Platform -ne [PlatformID]::Win32NT -or -not $Operation -or -not $Entry -or -not $Shortcut) {
        throw 'Windows, Operation, Entry and Shortcut are required.'
    }
    $product = $null
    $apps = $null
    $environmentKey = $null
    try {
        $edit = $Operation -in @('Add','Remove')
        $product = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Software\CodeWhale', $edit)
        $apps = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Software\Microsoft\Windows\CurrentVersion\Uninstall\CodeWhale')
        Assert-InstallOwner $product $apps $Entry $Shortcut ($Operation -in @('CheckInstall','CheckHost'))
        if ($Operation -in @('CheckInstall','Remove','CheckRemove') -and $null -ne $product -and
            $product.GetValueNames() -contains 'PendingCompiledHostDir') {
            throw 'Finish interrupted setup with the plugin host selected before changing this installation.'
        }
        if ($Operation -in @('Remove','CheckRemove')) {
            if ($product.GetValueNames() -contains 'PendingInstallDir') {
                throw 'Finish setup in this folder before uninstalling.'
            }
            $marker = Join-Path (Split-Path -Parent $Entry) '.codewhale-install'
            if ([IO.File]::GetAttributes($marker) -band [IO.FileAttributes]::ReadOnly) {
                throw 'The installation marker is read-only.'
            }
            $probe = [IO.File]::Open($marker, [IO.FileMode]::Open, [IO.FileAccess]::Read, [IO.FileShare]::None)
            $probe.Close()
        }
        if ($Operation -eq 'CheckHost') {
            Assert-HostOwner $product $Entry (Join-Path $PSScriptRoot 'host-check')
        }
        if ($edit -or $Operation -in @('CheckInstall','CheckHost')) {
            $environmentKey = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Environment', $edit)
        }
        if ($Operation -in @('CheckInstall','CheckHost') -and $null -ne $environmentKey -and
            $environmentKey.GetValueNames() -contains 'Path' -and
            -not (Test-SupportedPathKind ($environmentKey.GetValueKind('Path')))) {
            throw 'The user PATH has an unsupported registry type.'
        }
        if ($edit) {
            if ($null -eq $environmentKey -and $Operation -eq 'Add') {
                $environmentKey = [Microsoft.Win32.Registry]::CurrentUser.CreateSubKey('Environment')
            }
            if ($null -ne $environmentKey) {
                $changed = Set-RegistryPathEntry -RegistryKey $environmentKey -OwnerKey $product -RequestedOperation $Operation -RequestedEntry $Entry
                if ($changed) { Write-Host "User PATH updated: $Operation '$Entry'." }
            }
            else {
                $product.DeleteValue('UserPathReceiptV1', $false)
            }
        }
    }
    finally {
        foreach ($key in @($environmentKey, $apps, $product)) {
            if ($null -ne $key) { $key.Close() }
        }
    }
}
