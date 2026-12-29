param([string]$Python="python")
$ErrorActionPreference="Stop"
& "$PSScriptRoot/../check-ui.ps1" -Python $Python -Cases @('power','journey','compatibility')
