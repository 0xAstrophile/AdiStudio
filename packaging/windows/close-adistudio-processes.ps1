# AdiStudio installer helper: close every process whose executable lives
# inside the AdiStudio install folder (AdiStudio.exe, AdiStudio-VstHost.exe,
# scrcpy\adb.exe, scrcpy\scrcpy.exe, ...) so the installer/uninstaller can
# overwrite or delete their files. Processes with the same name running
# from any other folder (another app's adb/scrcpy) are left untouched.
#
# Exit code 0: no process from the install folder remains.
# Exit code 1: some process could not be closed.
param(
    [Parameter(Mandatory = $true)]
    [string]$InstallDir
)

$ErrorActionPreference = 'SilentlyContinue'

$root = [System.IO.Path]::GetFullPath($InstallDir).TrimEnd('\', '/')
$prefix = $root + '\'

# Never kill ourselves or the installer/uninstaller that launched us.
$exclude = @($PID)
$parent = (Get-CimInstance Win32_Process -Filter "ProcessId=$PID").ParentProcessId
if ($parent) { $exclude += [int]$parent }

function Get-InstallProcesses {
    Get-CimInstance Win32_Process | Where-Object {
        $_.ExecutablePath -and
        $_.ExecutablePath.StartsWith($prefix, [System.StringComparison]::OrdinalIgnoreCase) -and
        ($exclude -notcontains [int]$_.ProcessId) -and
        $_.Name -notin @('Uninstall.exe', 'AdiStudio-Setup.exe')
    }
}

for ($round = 0; $round -lt 3; $round++) {
    $targets = @(Get-InstallProcesses)
    if ($targets.Count -eq 0) { exit 0 }

    # 1) Ask politely first so AdiStudio can save its profile/session.
    foreach ($t in $targets) {
        $p = Get-Process -Id $t.ProcessId
        if ($p -and $p.MainWindowHandle -ne 0) {
            [void]$p.CloseMainWindow()
        }
    }
    $deadline = (Get-Date).AddSeconds(3)
    while ((Get-Date) -lt $deadline -and @(Get-InstallProcesses).Count -gt 0) {
        Start-Sleep -Milliseconds 200
    }

    # 2) Force-close whatever is left (adb server has no window and
    #    outlives AdiStudio, locking scrcpy\AdbWinApi.dll).
    foreach ($t in @(Get-InstallProcesses)) {
        Write-Output "Closing $($t.Name) (PID $($t.ProcessId)) from $root"
        Stop-Process -Id $t.ProcessId -Force
    }

    # 3) Wait until they are really gone (DLL handles released) before
    #    the installer writes files. A helper may respawn once while
    #    its parent dies, hence the outer rounds.
    $deadline = (Get-Date).AddSeconds(10)
    while ((Get-Date) -lt $deadline -and @(Get-InstallProcesses).Count -gt 0) {
        Start-Sleep -Milliseconds 200
    }
    if (@(Get-InstallProcesses).Count -eq 0) {
        # Small settle time so Windows releases the file handles.
        Start-Sleep -Milliseconds 300
        exit 0
    }
}

$remaining = @(Get-InstallProcesses)
foreach ($t in $remaining) {
    Write-Output "Still running: $($t.Name) (PID $($t.ProcessId)) $($t.ExecutablePath)"
}
exit 1
