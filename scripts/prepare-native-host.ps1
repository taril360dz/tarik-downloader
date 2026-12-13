$ErrorActionPreference = 'Stop'

$ProjectRoot = Split-Path -Parent $PSScriptRoot
$TauriDir = Join-Path $ProjectRoot 'src-tauri'
$HostManifest = Join-Path $TauriDir 'native-host\Cargo.toml'
$HostTargetDir = Join-Path $TauriDir 'target\native-host'
$HostSource = Join-Path $HostTargetDir 'release\tarik-native-host.exe'
$ResourceDir = Join-Path $TauriDir 'resources'
$HostDestination = Join-Path $ResourceDir 'tarik-native-host.exe'

if (-not (Test-Path -LiteralPath $HostManifest -PathType Leaf)) {
    throw "Native host Cargo manifest not found: $HostManifest"
}

Write-Host '[native-host] Building standalone native host...' -ForegroundColor Cyan
cargo build --release --manifest-path $HostManifest --target-dir $HostTargetDir
if ($LASTEXITCODE -ne 0) {
    throw "Standalone native host build failed with exit code $LASTEXITCODE"
}

if (-not (Test-Path -LiteralPath $HostSource -PathType Leaf)) {
    throw "Native host build completed but executable was not found: $HostSource"
}

New-Item -ItemType Directory -Force -Path $ResourceDir | Out-Null
Copy-Item -LiteralPath $HostSource -Destination $HostDestination -Force

if (-not (Test-Path -LiteralPath $HostDestination -PathType Leaf)) {
    throw "Failed to stage native host resource: $HostDestination"
}

Write-Host "[native-host] Staged: $HostDestination" -ForegroundColor Green
