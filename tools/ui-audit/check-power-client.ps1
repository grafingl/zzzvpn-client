# Windows / PowerShell 7. Use only a newly built client in --demo mode.
# Loading the existing script first runs its four unmodified demo/preview checks.
param([Parameter(Mandatory)][string]$Binaries, [Parameter(Mandatory)][string]$ClientPath)
$ErrorActionPreference='Stop'
$clientFile=Get-Item -LiteralPath $ClientPath
if ($clientFile.Name -ne 'zzzvpn-app.exe' -or $clientFile.VersionInfo.FileDescription -ne 'ZZZvpn'){
    throw 'Expected the ordinary client from cargo build --release --workspace.'
}
. "$PSScriptRoot/check-buttons.ps1" -Binaries $Binaries

$folder=Join-Path $output 'client'
$profile=Join-Path $folder ([guid]::NewGuid().ToString("N"))
$null=New-Item -ItemType Directory -Force -Path "$profile/ZZZvpn"
@{mute=$true;reduced=$false;light=$false;decor=0;eco=$false;stars=@(1,3)} |
    ConvertTo-Json | Set-Content -LiteralPath "$profile/ZZZvpn/demo.json" -Encoding Utf8
$info=[Diagnostics.ProcessStartInfo]::new($clientFile.FullName)
$info.UseShellExecute=$false
$info.CreateNoWindow=$true
$info.WindowStyle='Hidden'
$info.Environment['LOCALAPPDATA']=$profile
$info.ArgumentList.Add('--demo')
$clientProcess=[Diagnostics.Process]::Start($info)
try {
    for ($i=0; $i -lt 100; $i++) {
        $clientProcess.Refresh()
        if ($clientProcess.HasExited) { throw 'Unexpected early exit' }
        if ($clientProcess.MainWindowTitle -eq 'ZZZvpn · ДЕМО') { break }
        Start-Sleep -Milliseconds 100
    }
    if ($clientProcess.MainWindowTitle -ne 'ZZZvpn · ДЕМО') { throw 'Client did not confirm demo mode' }
    $clientWindow=$clientProcess.MainWindowHandle
    $demoRoot=[Windows.Automation.AutomationElement]::FromHandle($clientWindow)
    if ($demoRoot.Current.ProcessId -ne $clientProcess.Id) { throw 'Wrong process' }
    Start-Sleep -Milliseconds 1900
    $clock=[Diagnostics.Stopwatch]::StartNew()
    $samples=for ($i=0; $i -lt 43; $i++) {
        $until=$i*240-$clock.ElapsedMilliseconds
        if ($until -gt 0) { Start-Sleep -Milliseconds $until }
        $stamp=$clock.ElapsedMilliseconds
        Save-ButtonFrame $clientWindow (Join-Path $folder ("frame-{0:D3}.png" -f $i))
        [pscustomobject]@{frame=$i;milliseconds=$stamp}
    }
    $samples | Export-Csv -NoTypeInformation -Encoding Utf8 -LiteralPath "$folder/frames.csv"
    Close-ButtonDemo $demoRoot
    if (!$clientProcess.WaitForExit(6000) -or $clientProcess.ExitCode -ne 0) { throw 'Client demo did not exit' }
    if ((Test-Path -LiteralPath "$profile/ZZZvpn/servers.dat") -or (Test-Path -LiteralPath "$profile/ZZZvpn/ui.json")){
        throw 'Unexpected real client profile'
    }
    'Captured client --demo · 43 frames'
} finally {
    if (!$clientProcess.HasExited) {
        $clientProcess.Kill()
        $clientProcess.WaitForExit()
    }
    $clientProcess.Dispose()
}
