$ErrorActionPreference = 'Stop'
$ProjectRoot = Split-Path -Parent $PSScriptRoot
Push-Location $ProjectRoot
try {
    npm install
    if ($LASTEXITCODE -ne 0) { throw "npm install failed with exit code $LASTEXITCODE" }

    # npm automatically runs pretauri:build, which builds and stages the native host
    # before Tauri validates bundle.resources.
    npm run tauri:build
    if ($LASTEXITCODE -ne 0) { throw "Tauri build failed with exit code $LASTEXITCODE" }

    Write-Host 'Installer artifacts are in src-tauri\target\release\bundle.' -ForegroundColor Green
}
finally {
    Pop-Location
}
