$ErrorActionPreference = 'Stop'
$Root = Split-Path -Parent $PSScriptRoot
$Dist = Join-Path $Root 'dist'
$Out = Join-Path $Dist 'extensions'
New-Item -ItemType Directory -Force -Path $Dist | Out-Null
if (Test-Path $Out) { Remove-Item $Out -Recurse -Force }
foreach ($Browser in @('chromium', 'firefox')) {
  $Target = Join-Path $Out $Browser
  New-Item -ItemType Directory -Force -Path (Join-Path $Target 'icons') | Out-Null
  foreach ($File in @('background.js','content.js','page-hook.js','popup.js','popup.html','popup.css')) {
    Copy-Item (Join-Path $Root "extension\$File") $Target
  }
  Copy-Item (Join-Path $Root 'extension\icons\icon.svg') (Join-Path $Target 'icons')
  $Manifest = if ($Browser -eq 'chromium') { 'manifest.chromium.json' } else { 'manifest.firefox.json' }
  $Json = Get-Content (Join-Path $Root "extension\$Manifest") -Raw | ConvertFrom-Json
  $Json.version = '0.6.2'
  $ManifestPath = Join-Path $Target 'manifest.json'
  $ManifestJson = $Json | ConvertTo-Json -Depth 20
  [System.IO.File]::WriteAllText($ManifestPath, $ManifestJson, [System.Text.UTF8Encoding]::new($false))
  $Archive = Join-Path $Dist "tarik-downloader-$Browser-extension-v0.6.2.zip"
  if (Test-Path $Archive) { Remove-Item $Archive -Force }
  Compress-Archive -Path (Join-Path $Target '*') -DestinationPath $Archive -Force
}
Write-Host "Built Chromium and Firefox extensions in $Out"
