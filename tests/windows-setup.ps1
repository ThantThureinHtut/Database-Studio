param(
    [Parameter(Mandatory)][string]$Installer,
    [Parameter(Mandatory)][string]$ExecutableHash,
    [string]$ExpectedVersion,
    [string]$ThemeCatalogHash
)

$ErrorActionPreference = 'Stop'
$installRoot = Join-Path $env:LOCALAPPDATA 'Programs\DataStudio'
$exe = Join-Path $installRoot 'DataStudio.exe'
$shortcut = Join-Path ([Environment]::GetFolderPath('Programs')) 'DataStudio.lnk'
$uninstallKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\{98601820-CAAA-4AAC-A1FB-D5636BFACAE4}_is1'
$workspace = Join-Path $env:LOCALAPPDATA 'DataStudio\workspace-v1.json'
$log = Join-Path $env:RUNNER_TEMP 'datastudio-setup.log'
$flags = '/VERYSILENT /SUPPRESSMSGBOXES /NORESTART'

if ((Test-Path $installRoot) -or (Test-Path $shortcut) -or (Test-Path $uninstallKey) -or (Test-Path $workspace)) {
    throw 'Use a clean Windows test user for the installer smoke test.'
}

$setup = Start-Process $Installer -ArgumentList "$flags /LOG=""$log""" -Wait -PassThru
if ($setup.ExitCode -ne 0) {
    if (Test-Path $log) { Get-Content $log -Tail 40 }
    throw "Setup exited with code $($setup.ExitCode)."
}
if ((Get-FileHash $exe).Hash -ne $ExecutableHash) { throw 'Installed executable differs from the preview binary.' }
if (!(Test-Path (Join-Path $installRoot 'LICENSE'))) { throw 'Missing installed license.' }
if ($ThemeCatalogHash) {
    $themePack = Join-Path $installRoot 'themes\bearded'
    if ((Get-FileHash (Join-Path $themePack 'catalog.json')).Hash -ne $ThemeCatalogHash) {
        throw 'Installed theme catalog differs from the verified portable copy.'
    }
    foreach ($name in ('LICENSE', 'NOTICE.txt', 'upstream-source.tar.gz')) {
        if (!(Test-Path (Join-Path $themePack $name) -PathType Leaf)) {
            throw "Missing installed theme resource: $name"
        }
    }
}

if (!(Test-Path $shortcut)) { throw 'Missing Start menu shortcut.' }
$shell = New-Object -ComObject WScript.Shell
$link = $shell.CreateShortcut($shortcut)
if ($link.TargetPath -ne $exe -or $link.WorkingDirectory -ne $installRoot) {
    throw 'Start menu shortcut points outside the installation.'
}
$entry = Get-ItemProperty $uninstallKey
if ($ExpectedVersion -and $entry.DisplayVersion -ne $ExpectedVersion) { throw "Incorrect installed release version." }
if ($entry.DisplayName -notmatch '^DataStudio( |$)' -or $entry.NoRemove -eq 1) {
    throw 'DataStudio is missing its per-user uninstall entry.'
}
$uninstaller = $entry.UninstallString.Trim('"')
if ((Split-Path $uninstaller -Parent) -ne $installRoot -or !(Test-Path $uninstaller -PathType Leaf)) {
    throw 'Installed Apps points to a missing or unexpected uninstaller.'
}
Write-Host 'Verified the current-user installation, Start menu shortcut and Installed Apps entry.'

New-Item -ItemType Directory -Force (Split-Path $workspace -Parent) | Out-Null
Set-Content $workspace '{"version":3,"profiles":[]}'
$env:DATASTUDIO_SESSION_FILE = $workspace
$app = Start-Process $link.TargetPath -WorkingDirectory $link.WorkingDirectory -PassThru
try {
    $deadline = [DateTime]::UtcNow.AddSeconds(45)
    do {
        Start-Sleep -Milliseconds 500
        $app.Refresh()
        if ($app.HasExited) { throw 'Installed DataStudio exited before showing a window.' }
    } until ($app.MainWindowHandle -ne [IntPtr]::Zero -or [DateTime]::UtcNow -ge $deadline)
    if ($app.MainWindowHandle -eq [IntPtr]::Zero) { throw 'Installed DataStudio did not display a window.' }
    Write-Host 'The installed application displayed a native window.'
} finally {
    if (!$app.HasExited) { Stop-Process -Id $app.Id }
    $app.WaitForExit()
}

$workspaceHash = (Get-FileHash $workspace).Hash
$remove = Start-Process $uninstaller -ArgumentList $flags -Wait -PassThru
if ($remove.ExitCode -ne 0) { throw "Uninstall exited with code $($remove.ExitCode)." }
if ((Test-Path $exe) -or (Test-Path $shortcut) -or (Test-Path $uninstallKey)) {
    throw 'Uninstall left the app, Start menu shortcut or Installed Apps entry behind.'
}
if ((Get-FileHash $workspace).Hash -ne $workspaceHash) { throw 'Uninstall changed the test workspace.' }
Write-Host 'Uninstall removed the application and its shortcuts and preserved the workspace.'
