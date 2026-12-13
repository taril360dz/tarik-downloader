$ErrorActionPreference = 'Stop'
$regPath = 'HKCU:\Software\Mozilla\NativeMessagingHosts\com.tarik.downloader'
if (Test-Path $regPath) { Remove-Item -Path $regPath -Recurse -Force }
$manifest = Join-Path $env:APPDATA 'TariksDownloader\NativeMessagingHosts\com.tarik.downloader.firefox.json'
if (Test-Path $manifest) { Remove-Item -LiteralPath $manifest -Force }
Write-Host 'Firefox native host registration removed.'

foreach ($key in @('HKCU:\Software\Google\Chrome\NativeMessagingHosts\com.tarik.downloader','HKCU:\Software\Microsoft\Edge\NativeMessagingHosts\com.tarik.downloader')) {
  if (Test-Path $key) { Remove-Item -Path $key -Recurse -Force }
}
$chromiumManifest = Join-Path $env:APPDATA 'TariksDownloader\NativeMessagingHosts\com.tarik.downloader.chromium.json'
if (Test-Path $chromiumManifest) { Remove-Item -LiteralPath $chromiumManifest -Force }
