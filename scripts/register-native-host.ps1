param([string]$HostPath = '', [string]$ChromeExtensionId = '')
$ErrorActionPreference = 'Stop'
if ([string]::IsNullOrWhiteSpace($HostPath)) {
  $root = Split-Path -Parent $PSScriptRoot
  $HostPath = Join-Path $root 'src-tauri\target\release\tarik-native-host.exe'
}
if (!(Test-Path -LiteralPath $HostPath)) { throw "Native host executable not found: $HostPath" }
$manifestDir = Join-Path $env:APPDATA 'TariksDownloader\NativeMessagingHosts'
New-Item -ItemType Directory -Force -Path $manifestDir | Out-Null
$manifestPath = Join-Path $manifestDir 'com.tarik.downloader.firefox.json'
$manifest = @{ name='com.tarik.downloader'; description='Tarik Downloader native messaging host'; path=(Resolve-Path -LiteralPath $HostPath).Path; type='stdio'; allowed_extensions=@('tariks-downloader@local') }
$json = $manifest | ConvertTo-Json -Depth 5
[System.IO.File]::WriteAllText($manifestPath, $json, [System.Text.UTF8Encoding]::new($false))
$regPath = 'HKCU:\Software\Mozilla\NativeMessagingHosts\com.tarik.downloader'
New-Item -Force -Path $regPath | Out-Null
Set-Item -Path $regPath -Value $manifestPath
Write-Host "Firefox native host registered: $manifestPath"
if (-not [string]::IsNullOrWhiteSpace($ChromeExtensionId)) {
  $chromeManifestPath = Join-Path $manifestDir 'com.tarik.downloader.chromium.json'
  $chromeManifest = @{ name='com.tarik.downloader'; description='Tarik Downloader native messaging host'; path=(Resolve-Path -LiteralPath $HostPath).Path; type='stdio'; allowed_origins=@("chrome-extension://$ChromeExtensionId/") }
  [System.IO.File]::WriteAllText($chromeManifestPath, ($chromeManifest | ConvertTo-Json -Depth 5), [System.Text.UTF8Encoding]::new($false))
  foreach ($key in @('HKCU:\Software\Google\Chrome\NativeMessagingHosts\com.tarik.downloader','HKCU:\Software\Microsoft\Edge\NativeMessagingHosts\com.tarik.downloader')) {
    New-Item -Force -Path $key | Out-Null
    Set-Item -Path $key -Value $chromeManifestPath
  }
  Write-Host 'Chrome and Edge native hosts registered.'
}
