# PowerShell 7. Build non-elevated, install only by running the resulting Setup.
param(
    [string]$MakeNSIS = 'makensis.exe',
    [string]$CoreArchive,
    [switch]$Tests,
    [switch]$IsolatedWindowsTests,
    [string]$OutputDirectory
)
$ErrorActionPreference='Stop'
Set-Location $PSScriptRoot
function Get-RustConstant([string]$File, [string]$Name) {
    $text=Get-Content "crates/core/src/$File.rs" -Raw
    if($text -notmatch ('pub const '+$Name+': &str = "([^"]+)"')) {throw "Missing constant $Name"}
    return $Matches[1]
}
$name=Get-RustConstant lib APP_NAME
$coreVersion=Get-RustConstant mihomo VERSION
$checksum=Get-RustConstant mihomo EXE_SHA256
$manifest=Get-Content Cargo.toml -Raw
if($manifest -notmatch '(?m)^version = "(\d+\.\d+\.\d+)"'){throw 'Missing app version'}
$version=$Matches[1]
$displayVersion=$version -replace '\.0$','' 
$dist=if($OutputDirectory){
    [IO.Path]::GetFullPath($OutputDirectory, $PWD.Path)
}else{
    Join-Path $PWD "dist/$version-audit"
}
$stage=Join-Path $dist ("stage-"+[guid]::NewGuid().ToString('N'))
$files=Join-Path $stage 'files'
New-Item $files -ItemType Directory -Force | Out-Null
if(!$CoreArchive) {
    $archive="mihomo-windows-amd64-v1-$coreVersion.zip"
    $CoreArchive=Join-Path $dist $archive
    if(!(Test-Path -LiteralPath $CoreArchive)){
        Invoke-WebRequest "https://github.com/MetaCubeX/mihomo/releases/download/$coreVersion/$archive" -OutFile $CoreArchive
    }
}
$engine=Join-Path $files 'mihomo.exe'
$zip=[IO.Compression.ZipFile]::OpenRead((Resolve-Path $CoreArchive).Path)
try{
    $item=$zip.GetEntry('mihomo-windows-amd64-v1.exe')
    [IO.Compression.ZipFileExtensions]::ExtractToFile($item,$engine)
}finally{$zip.Dispose()}
if((Get-FileHash $engine -Algorithm SHA256).Hash -ne $checksum){throw 'Unexpected mihomo SHA-256'}
if($Tests){
    $env:MIHOMO=$engine
    cargo test --workspace --locked
    if($LASTEXITCODE){throw 'Tests failed'}
    if($IsolatedWindowsTests){
        cargo test -p zzzvpn-core --locked -- --ignored
        if($LASTEXITCODE){throw 'Network tests failed'}
        cargo test -p zzzvpn-app --locked https_profile_roundtrip -- --ignored
        if($LASTEXITCODE){throw 'HTTPS test failed'}
        cargo test -p zzzvpn-service --locked loopback_metrics -- --ignored
        if($LASTEXITCODE){throw 'Loopback traffic test failed'}
    }
    cargo fmt --all --check
    if($LASTEXITCODE){throw 'Formatting failed'}
    cargo clippy --locked --workspace --all-targets -- -D warnings
    if($LASTEXITCODE){throw 'Clippy failed'}
}
cargo build --release --locked --workspace
if($LASTEXITCODE){throw 'Build failed'}
$target=if($env:CARGO_TARGET_DIR){$env:CARGO_TARGET_DIR}else{'target'}
if($env:CARGO_BUILD_TARGET){$target=Join-Path $target $env:CARGO_BUILD_TARGET}
Copy-Item "$target/release/zzzvpn-app.exe" "$files/$name.exe"
Copy-Item "$target/release/zzzvpn-service.exe" "$files/$name Service.exe"
Copy-Item installer/mihomo-LICENSE.txt "$files/mihomo-LICENSE.txt"
Copy-Item README.md,DEVICE.md,ASSETS.md -Destination $files
$licenses=New-Item "$files/licenses" -ItemType Directory
Copy-Item crates/app/assets/audio/*.txt,crates/app/assets/fonts/*.txt,crates/app/assets/flags-MIT.txt -Destination $licenses
"mihomo $coreVersion (unmodified) https://github.com/MetaCubeX/mihomo/tree/$coreVersion" | Set-Content "$files/mihomo-SOURCE.txt"
$priorPayload=$env:ZZZVPN_PACKAGE
$priorHelper=$env:ZZZVPN_HELPER
try{
    $env:ZZZVPN_HELPER=(Resolve-Path "$files/$name Service.exe").Path
    cargo build --locked --release -p zzzvpn-app --features uninstaller
    if($LASTEXITCODE){throw 'Maintenance UI build failed'}
    $remover=Join-Path $stage "maintenance.exe"
    Copy-Item "$target/release/zzzvpn-app.exe" $remover
    & $MakeNSIS /V2 /WX /INPUTCHARSET UTF8 "/DAPP_NAME=$name" "/DAPP_VERSION=$version" "/DDISPLAY_VERSION=$displayVersion" "/DFILES=$files" "/DREMOVER=$remover" "/DOUTPUT=$stage/engine.exe" installer/setup.nsi
    if($LASTEXITCODE){throw 'NSIS failed'}
    $env:ZZZVPN_PACKAGE=(Resolve-Path "$stage/engine.exe").Path
    cargo build --locked --release -p zzzvpn-app --features installer
    if($LASTEXITCODE){throw 'Setup shell failed'}
    Copy-Item "$target/release/zzzvpn-app.exe" "$stage/$name-Setup.exe"
}finally{
    $env:ZZZVPN_PACKAGE=$priorPayload
    $env:ZZZVPN_HELPER=$priorHelper
}
cargo build --locked --release -p zzzvpn-app --features demo-only
if($LASTEXITCODE){throw 'Demo build failed'}
Copy-Item "$target/release/zzzvpn-app.exe" "$stage/$name-Demo.exe"
cargo build --release --locked --workspace
if($LASTEXITCODE){throw 'Restore app target failed'}
Move-Item -LiteralPath "$stage/$name-Setup.exe" -Destination "$dist/$name-Setup.exe" -Force
Move-Item -LiteralPath "$stage/$name-Demo.exe" -Destination "$dist/$name-Demo.exe" -Force
$resolved=(Resolve-Path -LiteralPath $stage).Path
if(([IO.Path]::GetDirectoryName($resolved) -eq $dist) -and ([IO.Path]::GetFileName($resolved) -match '^stage-[0-9a-f]{32}$')){
    Remove-Item -LiteralPath $resolved -Recurse -Force
}
Get-FileHash "$dist/$name-Setup.exe","$dist/$name-Demo.exe" | Format-Table -AutoSize
