# PowerShell 7. Uses only synthetic data and a private LOCALAPPDATA.
param([string]$Python="python", [switch]$Release, [string[]]$Cases=@())
$ErrorActionPreference="Stop"
$flags=@()
if ($Release) { $flags+="--release" }
& $Python "$PSScriptRoot/ui-audit/capture.py" @flags @Cases
if($LASTEXITCODE){throw "UI scenario failed"}
if(!$Cases.Count -or $Cases -contains "power"){
    & $Python "$PSScriptRoot/ui-audit/check_power.py"
    if($LASTEXITCODE){throw "Power button check failed"}
}
