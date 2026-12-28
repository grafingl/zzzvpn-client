# Windows / PowerShell 7. Control only a fresh standalone demo via UI Automation.
# No registry changes, Windows sign-out, service calls, real clipboard or global input.
param([string]$DemoPath,[int]$Cycles = 20,[string]$OutputPath)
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
    Start-Sleep -Milliseconds 660
}


$output=if ($OutputPath) { [IO.Path]::GetFullPath($OutputPath,$PWD.Path) } else { Join-Path $project "target/demo-resources.csv" }
$readings=[Collections.Generic.List[object]]::new()
function Add-DemoSample([string]$Phase,[int]$Pass){
    $demo.Refresh()
    $readings.Add([pscustomobject]@{
        phase=$Phase
        cycle=$Pass
        seconds=[Math]::Round($timer.Elapsed.TotalSeconds,3)
        cpu_seconds=[Math]::Round($demo.TotalProcessorTime.TotalSeconds,4)
        cpu_count=[Environment]::ProcessorCount
        working_MiB=[Math]::Round($demo.WorkingSet64/1MB,3)
        private_MiB=[Math]::Round($demo.PrivateMemorySize64/1MB,3)
        handles=$demo.HandleCount
        threads=$demo.Threads.Count
    })
}
$start=[Diagnostics.ProcessStartInfo]::new($exe.FullName)
$start.UseShellExecute=$false
$start.CreateNoWindow=$true
$start.WindowStyle='Hidden'
$start.Environment['LOCALAPPDATA']=$scratch
$start.ArgumentList.Add('--demo')
New-Item -ItemType Directory -Path "$scratch/ZZZvpn" | Out-Null
'{"mute":true,"decor":0.88,"stars":[1,3]}'|Set-Content -LiteralPath "$scratch/ZZZvpn/demo.json" -Encoding utf8
$timer=[Diagnostics.Stopwatch]::StartNew()
$demo=[Diagnostics.Process]::Start($start)
try{
    for($i=0;$i -lt 100;$i++){
        Start-Sleep -Milliseconds 100
        $demo.Refresh()
        if($demo.HasExited){throw "unexpected early exit"}
        if($demo.MainWindowTitle -eq "ZZZvpn · ДЕМО"){break}
    }
    $hwnd=$demo.MainWindowHandle
    $root=[Windows.Automation.AutomationElement]::FromHandle($hwnd)
    if($root.Current.ProcessId -ne $demo.Id){throw "Unexpected window"}
    Start-Sleep -Milliseconds 900
    Add-DemoSample "ready" 0
    for ($pass=1;$pass -le $Cycles;$pass++){
        foreach($page in "Серверы","Избранное","Статистика","Настройки","О программе","Главная"){
            Invoke-DemoControl $root $page
            Add-DemoSample $page $pass
        }
        if(($pass%5) -eq 0){"Demo cycles $pass"}
    }
    Invoke-DemoControl $root "Скрыть в трей"
    for($i=0;$i -le 8;$i++){
        Add-DemoSample "tray" $i
        Start-Sleep -Milliseconds 1800
    }
    $second=[Diagnostics.Process]::Start($start)
    try{
       if(!$second.WaitForExit(6000) -or $second.ExitCode -ne 0){throw "second launch did not hand off"}
    }finally{
       if(!$second.HasExited){$second.Kill();$second.WaitForExit()}
       $second.Dispose()
    }
    Start-Sleep -Milliseconds 1400
    $demo.Refresh()
    if($demo.MainWindowTitle -ne "ZZZvpn · ДЕМО"){throw "window did not return"}
    $root=[Windows.Automation.AutomationElement]::FromHandle($demo.MainWindowHandle)
    if($root.Current.ProcessId -ne $demo.Id){throw "Unexpected session"}
    Add-DemoSample "restored" 0
    Invoke-DemoControl $root 'О программе'
    Invoke-DemoControl $root 'Выйти'
    if(!$demo.WaitForExit(6000) -or $demo.ExitCode -ne 0){throw 'Exit failed'}
    if((Test-Path "$scratch/ZZZvpn/servers.dat") -or (Test-Path "$scratch/ZZZvpn/ui.json")){throw 'Unexpected real profile'}
    "Demo resource sampling finished. Tray hand-off and clean exit verified."
}finally{
    $readings|Export-Csv -LiteralPath $output -NoTypeInformation -Encoding UTF8
    if(!$demo.HasExited){$demo.Kill();$demo.WaitForExit()}
    $demo.Dispose()
    $actual=(Resolve-Path -LiteralPath $scratch).Path
    if([IO.Path]::GetDirectoryName($actual) -eq $target -and [IO.Path]::GetFileName($actual) -match '^demo-check-[0-9a-f]{32}$' -and !((Get-Item -LiteralPath $actual).Attributes -band [IO.FileAttributes]::ReparsePoint)){
        Remove-Item -LiteralPath $actual -Recurse -Force
    }
}
