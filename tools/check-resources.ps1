param([string]$Python="python")
$ErrorActionPreference="Stop"
& $Python "$PSScriptRoot/ui-audit/benchmark.py"
if($LASTEXITCODE){throw "Directory or minimized rendering regression"}
