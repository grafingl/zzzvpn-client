# Windows / PowerShell 7. Control only a fresh standalone demo via UI Automation.
# No registry changes, Windows sign-out, service calls, real clipboard or global input.
param([string]$DemoPath)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes
$project = (Resolve-Path "$PSScriptRoot/..").Path
if (!$DemoPath) {
    $manifest = Get-Content "$project/Cargo.toml" -Raw
    if ($manifest -notmatch '(?m)^version = "(\d+\.\d+\.\d+)"') { throw 'No version' }
    $DemoPath = Join-Path $project "dist/$($Matches[1])-audit/ZZZvpn-Demo.exe"
}
$exe = Get-Item -LiteralPath $DemoPath
if ($exe.Name -ne 'ZZZvpn-Demo.exe' -or $exe.VersionInfo.FileDescription -ne 'ZZZvpn · Демо без VPN') {
    throw 'Expected the standalone demo release'
}
# A separate LOCALAPPDATA selects a separate demo event. Controls are bound
# to the new process ID before any action, never to an existing desktop app.
$target = (New-Item -ItemType Directory -Force -Path "$project/target").FullName
$scratch = (New-Item -ItemType Directory -Path "$target/demo-check-$([Guid]::NewGuid().ToString('N'))").FullName

function Invoke-DemoControl($Root, [string]$Name) {
    $match = [Windows.Automation.PropertyCondition]::new([Windows.Automation.AutomationElement]::NameProperty, $Name)
    for ($i = 0; $i -lt 24; $i++) {
        $item = $Root.FindFirst([Windows.Automation.TreeScope]::Descendants, $match)
        if ($item) { break }
        Start-Sleep -Milliseconds 200
    }
    if (!$item) { throw "Missing demo control $Name" }
    $toggle = [Windows.Automation.TogglePattern]::Pattern
    if ($item.GetSupportedPatterns() -contains $toggle) {
        $item.GetCurrentPattern($toggle).Toggle()
    } else {
        $item.GetCurrentPattern([Windows.Automation.InvokePattern]::Pattern).Invoke()
    }
    Start-Sleep -Milliseconds 550
}

function Invoke-DevicePanelClose($Root) {
    $match=[Windows.Automation.PropertyCondition]::new([Windows.Automation.AutomationElement]::NameProperty, 'Закрыть')
    $buttons=$Root.FindAll([Windows.Automation.TreeScope]::Descendants, $match)
    if (!$buttons.Count) { throw 'Device close button missing' }
    $buttons[$buttons.Count-1].GetCurrentPattern([Windows.Automation.InvokePattern]::Pattern).Invoke()
    Start-Sleep -Milliseconds 500
}

function Test-DemoSession([bool]$Login) {
    $info = [Diagnostics.ProcessStartInfo]::new($exe.FullName)
    $info.UseShellExecute = $false
    $info.CreateNoWindow = $true
    $info.WindowStyle = 'Hidden'
    $info.Environment['LOCALAPPDATA'] = $scratch
    $info.ArgumentList.Add('--demo')
    if ($Login) { $info.ArgumentList.Add('--login') }
    $demo = [Diagnostics.Process]::Start($info)
    try {
        for ($i = 0; $i -lt 100; $i++) {
            Start-Sleep -Milliseconds 100
            $demo.Refresh()
            if ($demo.HasExited) { throw 'Unexpected early exit' }
            if ($demo.MainWindowTitle -eq 'ZZZvpn · ДЕМО') { break }
        }
        if ($demo.MainWindowTitle -ne 'ZZZvpn · ДЕМО') { throw 'Missing demo window' }
        $root = [Windows.Automation.AutomationElement]::FromHandle($demo.MainWindowHandle)
        if ($root.Current.ProcessId -ne $demo.Id) { throw 'Unexpected process' }
        Start-Sleep -Milliseconds 900
        $bounds = $root.Current.BoundingRectangle
        if (!$Login) {
            if ($bounds.Height -le $bounds.Width) { throw 'Expected a vertical first launch' }
            Invoke-DemoControl $root 'Горизонтально'
            $bounds = $root.Current.BoundingRectangle
            if ($bounds.Width -le $bounds.Height) { throw 'Could not switch to horizontal layout' }
            Invoke-DemoControl $root 'Настройки'
            Invoke-DemoControl $root 'Приватность'
            Invoke-DemoControl $root 'Применять при подключении VPN'
            Invoke-DemoControl $root 'Включить'
            Invoke-DevicePanelClose $root
            Invoke-DemoControl $root 'Главная'
            Invoke-DemoControl $root 'Двойной VPN'
            Invoke-DemoControl $root 'NL Амстердам'
            Invoke-DemoControl $root 'Подключить'
            Start-Sleep -Milliseconds 3200
            Invoke-DemoControl $root 'Отпечаток устройства. По выходу VPN · Частично'
            Invoke-DemoControl $root 'Проверить отпечаток'
            Invoke-DemoControl $root 'Перечитать'
            Invoke-DevicePanelClose $root
            Invoke-DemoControl $root 'Отпечаток устройства. По выходу VPN · Частично'
            Invoke-DemoControl $root 'Применять при подключении VPN'
            Invoke-DemoControl $root 'Применить сейчас'
            Invoke-DevicePanelClose $root
            Invoke-DemoControl $root 'Серверы'
            Invoke-DemoControl $root 'Главная'
            Invoke-DemoControl $root 'Поменять вход и выход'
            Start-Sleep -Milliseconds 3200
            Invoke-DemoControl $root 'Настройки'
            Invoke-DemoControl $root 'При входе'
            Invoke-DemoControl $root 'Запускать ZZZvpn при входе'
            Invoke-DemoControl $root 'Подключаться к последнему серверу'
        } else {
            if ($bounds.Width -le $bounds.Height) { throw 'Saved horizontal layout was ignored' }
            Start-Sleep -Milliseconds 3200
            Invoke-DemoControl $root 'Отключить'
            Start-Sleep -Milliseconds 900
        }
        Invoke-DemoControl $root 'О программе'
        Invoke-DemoControl $root 'Выйти'
        if (!$demo.WaitForExit(6000) -or $demo.ExitCode -ne 0) { throw 'Demo did not exit cleanly' }
    } finally {
        if (!$demo.HasExited) {
            $demo.Kill()
            $demo.WaitForExit()
        }
        $demo.Dispose()
    }
}

try {
    New-Item -ItemType Directory -Path "$scratch/ZZZvpn" | Out-Null
    $profile = Join-Path $scratch 'ZZZvpn/demo.json'
    '{"mute":true,"stars":[1,3]}' | Set-Content -LiteralPath $profile -Encoding utf8
    foreach ($login in $false, $true) {
        Test-DemoSession $login
        $prefs = Get-Content -LiteralPath $profile -Raw | ConvertFrom-Json
        if ($prefs.vertical -ne $false -or !$prefs.demo_double -or !$prefs.connect_at_login -or !$prefs.launch_at_login -or
            $prefs.demo_entry -ne 1 -or $prefs.demo_server -ne 2 -or $prefs.demo_mode -ne 'tun') {
            throw 'Unexpected pair, mode or sign-in preferences'
        }
        if ((Test-Path "$scratch/ZZZvpn/servers.dat") -or (Test-Path "$scratch/ZZZvpn/ui.json")) {
            throw 'Unexpected real profile'
        }
    }
    'Demo verified. Vertical first launch and saved horizontal choice. Device enabled, read back and disabled during the simulated chain. Swapped pair, simulated sign-in, disconnect and two clean exits.'
} finally {
    $actual = (Resolve-Path -LiteralPath $scratch).Path
    if ([IO.Path]::GetDirectoryName($actual) -eq $target -and [IO.Path]::GetFileName($actual) -match '^demo-check-[0-9a-f]{32}$') {
        Remove-Item -LiteralPath $actual -Recurse -Force
    }
}
