# Windows / PowerShell 7. Capture only the new demo and the read-only setup preview.
param([string]$Binaries="dist/1.0")
$ErrorActionPreference="Stop"
$project=(Resolve-Path -LiteralPath "$PSScriptRoot/../..").Path
$bin=(Resolve-Path -LiteralPath (Join-Path $project $Binaries)).Path
$output=Join-Path $project "target/ui-audit/button-frames"
Add-Type -AssemblyName System.Drawing
Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes
Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
public static class ButtonFrames {
    [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr hwnd,IntPtr dc,uint flags);
    [DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr hwnd, out RECT rc);
    [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L,T,R,B; }
}
"@
[void][ButtonFrames]::SetProcessDPIAware()

function Save-ButtonFrame([IntPtr]$Window,[string]$OutputPath){
    $area=[ButtonFrames+RECT]::new()
    if(![ButtonFrames]::GetClientRect($Window,[ref]$area)){throw 'Invalid test window'}
    if($area.R -le 0 -or $area.B -le 0){throw "Empty frame $($area.R) x $($area.B)"}
    $bitmap=[Drawing.Bitmap]::new($area.R,$area.B)
    try{
        $dc=[Drawing.Graphics]::FromImage($bitmap)
        $device=$dc.GetHdc()
        try{$printed=[ButtonFrames]::PrintWindow($Window,$device,3)}
        finally{$dc.ReleaseHdc($device);$dc.Dispose()}
        if(!$printed){throw "No frame"}
        $bitmap.Save($OutputPath,[Drawing.Imaging.ImageFormat]::Png)
    }finally{$bitmap.Dispose()}
}

function Close-ButtonDemo($Root){
    foreach($name in 'О программе','Выйти'){
        $match=[Windows.Automation.PropertyCondition]::new([Windows.Automation.AutomationElement]::NameProperty,$name)
        $item=$null
        for($i=0;$i -lt 24;$i++){
            $item=$Root.FindFirst([Windows.Automation.TreeScope]::Descendants,$match)
            if($item){break}
            Start-Sleep -Milliseconds 180
        }
        if(!$item){throw "Missing demo control $name"}
        $item.GetCurrentPattern([Windows.Automation.InvokePattern]::Pattern).Invoke()
        Start-Sleep -Milliseconds 590
    }
}
foreach($scenario in 'demo','setup','demo-reduced','setup-reduced'){
    $isDemo=$scenario.StartsWith("demo")
    $reduced=$scenario.EndsWith("reduced")
    $exe=if($isDemo){'ZZZvpn-Demo.exe'}else{'ZZZvpn-Setup.exe'}
    $file=Get-Item -LiteralPath (Join-Path $bin $exe)
    $description=if($isDemo){'ZZZvpn · Демо без VPN'}else{'Установка ZZZvpn'}
    if($file.VersionInfo.FileDescription -ne $description){throw 'Wrong test binary'}
    $base=Join-Path $output $scenario
    $scratch=Join-Path $base ([guid]::NewGuid().ToString("N"))
    $null=New-Item -ItemType Directory -Force -Path "$scratch/ZZZvpn"
    $prefs=@{mute=$true;reduced=$reduced;light=$false;decor=0;eco=$true;stars=@(1,3)}
    $config=if($isDemo){'demo.json'}else{'ui.json'}
    $prefs|ConvertTo-Json|Set-Content -LiteralPath "$scratch/ZZZvpn/$config" -Encoding Utf8
    $start=[Diagnostics.ProcessStartInfo]::new($file.FullName)
    $start.UseShellExecute=$false
    $start.WindowStyle='Hidden'
    $start.CreateNoWindow=$true
    $start.Environment['LOCALAPPDATA']=$scratch
    if($isDemo){$start.ArgumentList.Add('--demo')}
    else{foreach($arg in '--preview','--new','--vertical','--dark'){$start.ArgumentList.Add($arg)}}
    $caption=if($isDemo){"ZZZvpn · ДЕМО"}else{"Установка ZZZvpn"}
    $process=[Diagnostics.Process]::Start($start)
    try{
        for($i=0;$i -lt 100;$i++){
            Start-Sleep -Milliseconds 100
            $process.Refresh()
            if($process.HasExited){throw "Unexpected exit in $scenario"}
            if($process.MainWindowTitle -eq $caption){break}
        }
        if($process.MainWindowTitle -ne $caption){throw "Missing test window $caption"}
        Start-Sleep -Milliseconds 400
        $process.Refresh()
        $window=$process.MainWindowHandle
        $root=[Windows.Automation.AutomationElement]::FromHandle($window)
        if($root.Current.ProcessId -ne $process.Id){throw "Wrong process"}
        Start-Sleep -Milliseconds 1700
        $watch=[Diagnostics.Stopwatch]::StartNew()
        $count=if($reduced){9}else{43}
        $times=for($i=0;$i -lt $count;$i++){
            $wait=$i*240-$watch.ElapsedMilliseconds
            if($wait -gt 0){Start-Sleep -Milliseconds $wait}
            $now=$watch.ElapsedMilliseconds
            $path=Join-Path $base ("frame-{0:D3}.png" -f $i)
            Save-ButtonFrame $window $path
            [pscustomobject]@{frame=$i;milliseconds=$now}
        }
        $times|Export-Csv -NoTypeInformation -Encoding Utf8 -LiteralPath "$base/frames.csv"
        if($isDemo){Close-ButtonDemo $root}else{[void]$process.CloseMainWindow()}
        if(!$process.WaitForExit(6000) -or $process.ExitCode -ne 0){throw "Close failed"}
        if(Test-Path -LiteralPath "$scratch/ZZZvpn/servers.dat"){throw "Unexpected VPN profile"}
        "Captured $scenario · $count frames"
    }finally{
        if(!$process.HasExited){$process.Kill();$process.WaitForExit()}
        $process.Dispose()
    }
}
