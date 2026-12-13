!include LogicLib.nsh
!macro NSIS_HOOK_POSTINSTALL
  CreateDirectory "$APPDATA\TariksDownloader\NativeMessagingHosts"
  FileOpen $0 "$APPDATA\TariksDownloader\NativeMessagingHosts\com.tarik.downloader.firefox.json" w
  FileWrite $0 "{$\"name$\":$\"com.tarik.downloader$\",$\"description$\":$\"Tarik Downloader native messaging host$\",$\"path$\":$\"$INSTDIR/resources/tarik-native-host.exe$\",$\"type$\":$\"stdio$\",$\"allowed_extensions$\":[ $\"tariks-downloader@local$\" ]}"
  FileClose $0
  WriteRegStr HKCU "Software\Mozilla\NativeMessagingHosts\com.tarik.downloader" "" "$APPDATA\TariksDownloader\NativeMessagingHosts\com.tarik.downloader.firefox.json"
  ReadRegDWORD $1 HKCU "Software\TariksDownloader" "StartWithWindows"
  ${If} $1 == 1
    WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "TariksDownloader" "$\"$INSTDIR\tariks-downloader.exe$\" --background"
  ${EndIf}
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "TariksDownloader"
  DeleteRegKey HKCU "Software\Mozilla\NativeMessagingHosts\com.tarik.downloader"
  Delete "$APPDATA\TariksDownloader\NativeMessagingHosts\com.tarik.downloader.firefox.json"
!macroend
