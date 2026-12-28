# PowerShell 7. Uses only the preview path of an already built installer.
param([string]$SetupPath)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes
$project = (Resolve-Path "$PSScriptRoot/..").Path
if (!$SetupPath) {
    $manifest = Get-Content "$project/Cargo.toml" -Raw
    if ($manifest -notmatch '(?m)^version = "(\d+\.\d+\.\d+)"') { throw 'No version' }
    $SetupPath = Join-Path $project "dist/$($Matches[1])-audit/ZZZvpn-Setup.exe"
}
$exe = Get-Item -LiteralPath $SetupPath
if ($exe.Name -ne 'ZZZvpn-Setup.exe' -or $exe.VersionInfo.FileDescription -ne 'Установка ZZZvpn') {
    throw 'Expected the ZZZvpn setup bundle'
}
function Find-SetupControl($Root, [string]$Name) {
    $match = [Windows.Automation.PropertyCondition]::new([Windows.Automation.AutomationElement]::NameProperty, $Name)
    $Root.FindFirst([Windows.Automation.TreeScope]::Descendants, $match)
}
function Invoke-PreviewAction($Root, [string]$Name) {
    if ($Name -notin @('Удалить', 'Отмена')) { throw 'Only confirmation and cancellation are tested' }
    $item = Find-SetupControl $Root $Name
    if (!$item) { throw "Missing $Name" }
    $item.GetCurrentPattern([Windows.Automation.InvokePattern]::Pattern).Invoke()
    Start-Sleep -Milliseconds 480
}
foreach ($mode in '--new', '--data', '--update') {
    $profile = Join-Path $project ("target/preview-test-" + [Guid]::NewGuid().ToString('N'))
    $info = [Diagnostics.ProcessStartInfo]::new($exe.FullName)
    $info.UseShellExecute = $false
    $info.CreateNoWindow = $true
    $info.WindowStyle = 'Hidden'
    $info.Environment['LOCALAPPDATA'] = $profile
    $info.ArgumentList.Add('--preview')
    $info.ArgumentList.Add($mode)
    $proc = [Diagnostics.Process]::Start($info)
    try {
        $caption = if ($mode -eq '--update') { 'Обновление ZZZvpn' } else { 'Установка ZZZvpn' }
        for ($i = 0; $i -lt 100; $i++) {
            Start-Sleep -Milliseconds 100
            $proc.Refresh()
            if ($proc.HasExited) { throw 'Unexpected early exit' }
            if ($proc.MainWindowTitle -eq $caption) { break }
        }
        if ($proc.MainWindowTitle -ne $caption) { throw 'Incorrect setup mode' }
        $root = [Windows.Automation.AutomationElement]::FromHandle($proc.MainWindowHandle)
        if ($root.Current.ProcessId -ne $proc.Id) { throw 'Preview identity check failed' }
        Start-Sleep -Milliseconds 1250
        $slider = Find-SetupControl $root 'Музыка'
        if (!$slider) { throw 'No music slider' }
        $pattern = [Windows.Automation.RangeValuePattern]::Pattern
        $range = $slider.GetCurrentPattern($pattern)
        if ($range.Current.Minimum -ne 0 -or $range.Current.Maximum -ne 100 -or $range.Current.Value -ne 5) {
            throw 'Unexpected music range or initial value'
        }
        foreach ($level in 35, 0, 100, 5) {
            $range.SetValue($level)
            Start-Sleep -Milliseconds 350
            $range = (Find-SetupControl $root 'Музыка').GetCurrentPattern($pattern)
            if ($range.Current.Value -ne $level) { throw "Incorrect level $level" }
        }
        if ($mode -ne '--new') {
            Invoke-PreviewAction $root 'Удалить'
            if (!(Find-SetupControl $root 'Удалить полностью')) { throw 'Missing confirmation' }
            Invoke-PreviewAction $root 'Отмена'
            if (Find-SetupControl $root 'Удалить полностью') { throw 'Cancel failed' }
        }
        [void]$proc.CloseMainWindow()
        if (!$proc.WaitForExit(5500) -or $proc.ExitCode -ne 0) { throw 'Setup did not exit cleanly' }
        if (Test-Path -LiteralPath (Join-Path $profile 'ZZZvpn')) { throw 'Preview created a client profile' }
        "Verified $mode in muted preview"
    } finally {
        if (!$proc.HasExited) {
            $proc.Kill()
            $proc.WaitForExit()
        }
        $proc.Dispose()
    }
}
