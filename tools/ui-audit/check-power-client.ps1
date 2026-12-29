param([string]$Python="python")
$ErrorActionPreference="Stop"
cargo test --locked -p zzzvpn-app power_fx
if($LASTEXITCODE){throw "Power model regression"}
& "$PSScriptRoot/check-buttons.ps1" -Python $Python
