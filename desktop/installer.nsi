!ifndef VERSION
  !define VERSION "2.1.0"
!endif
!ifndef EXE_PATH
  !define EXE_PATH "target\x86_64-pc-windows-msvc\release\DeskBridge.exe"
!endif
!ifndef OUT_FILE
  !define OUT_FILE "release\DeskBridge-Setup-${VERSION}-win-x64.exe"
!endif

Name "DeskBridge ${VERSION}"
OutFile "${OUT_FILE}"
InstallDir "$LOCALAPPDATA\Programs\DeskBridge"
InstallDirRegKey HKCU "Software\DeskBridge" "InstallDir"
RequestExecutionLevel user
Icon "icons\icon.ico"
UninstallIcon "icons\icon.ico"
SetCompressor /SOLID lzma
ShowInstDetails show
ShowUninstDetails show

VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "DeskBridge"
VIAddVersionKey "CompanyName" "Kabron Kline"
VIAddVersionKey "FileDescription" "DeskBridge Remote Desktop Support Installer"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "LegalCopyright" "Copyright © Kabron Kline"
VIAddVersionKey "OriginalFilename" "DeskBridge-Setup.exe"
VIAddVersionKey "InternalName" "DeskBridge-Setup"

Page directory
Page instfiles
UninstPage uninstConfirm
UninstPage instfiles

Section "DeskBridge" SecMain
  ; Stop any running DeskBridge instance cleanly before replacing the binary
  ClearErrors
  nsExec::ExecToStack '"$SYSDIR\taskkill.exe" /F /IM DeskBridge.exe'
  Pop $0
  Pop $1
  StrCmp $0 "0" _kill_ok
  StrCmp $0 "128" _kill_ok
  StrCmp $0 "error" _kill_ok
    MessageBox MB_OK|MB_ICONSTOP "Unable to stop a running DeskBridge process (code $0). If DeskBridge is running as Administrator, please close it first and retry."
    Abort
  _kill_ok:
  Sleep 350
  SetOutPath "$INSTDIR"
  File /oname=DeskBridge.exe "${EXE_PATH}"
  WriteUninstaller "$INSTDIR\Uninstall.exe"

  WriteRegStr HKCU "Software\DeskBridge" "InstallDir" "$INSTDIR"

  ; Refresh stale HKCU Run entry if user enabled unattended standby in a Portable build
  ReadRegStr $2 HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "DeskBridge"
  StrCmp $2 "" +2 0
    WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "DeskBridge" '"$INSTDIR\DeskBridge.exe" --standby'

  ; URL Protocol: deskbridge://
  WriteRegStr HKCU "Software\Classes\deskbridge" "" "URL:DeskBridge Protocol"
  WriteRegStr HKCU "Software\Classes\deskbridge" "URL Protocol" ""
  WriteRegStr HKCU "Software\Classes\deskbridge\DefaultIcon" "" "$INSTDIR\DeskBridge.exe,0"
  WriteRegStr HKCU "Software\Classes\deskbridge\shell\open\command" "" '"$INSTDIR\DeskBridge.exe" "%1"'

  ; File Association: .deskbridge
  WriteRegStr HKCU "Software\Classes\.deskbridge" "" "DeskBridge.Session"
  WriteRegStr HKCU "Software\Classes\DeskBridge.Session" "" "DeskBridge Support Session"
  WriteRegStr HKCU "Software\Classes\DeskBridge.Session\DefaultIcon" "" "$INSTDIR\DeskBridge.exe,0"
  WriteRegStr HKCU "Software\Classes\DeskBridge.Session\shell\open\command" "" '"$INSTDIR\DeskBridge.exe" "%1"'

  ; Start Menu & Desktop Shortcuts
  CreateDirectory "$SMPROGRAMS\DeskBridge"
  CreateShortcut "$SMPROGRAMS\DeskBridge\DeskBridge.lnk" "$INSTDIR\DeskBridge.exe"
  CreateShortcut "$SMPROGRAMS\DeskBridge\Uninstall DeskBridge.lnk" "$INSTDIR\Uninstall.exe"
  CreateShortcut "$DESKTOP\DeskBridge.lnk" "$INSTDIR\DeskBridge.exe"

  ; Add/Remove Programs
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\DeskBridge" "DisplayName" "DeskBridge"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\DeskBridge" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\DeskBridge" "Publisher" "Kabron Kline"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\DeskBridge" "DisplayIcon" "$INSTDIR\DeskBridge.exe"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\DeskBridge" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegDWORD HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\DeskBridge" "NoModify" 1
  WriteRegDWORD HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\DeskBridge" "NoRepair" 1
SectionEnd

Section "Uninstall"
  ClearErrors
  nsExec::ExecToStack '"$SYSDIR\taskkill.exe" /F /IM DeskBridge.exe'
  Pop $0
  Pop $1
  StrCmp $0 "0" _ukill_ok
  StrCmp $0 "128" _ukill_ok
  StrCmp $0 "error" _ukill_ok
    MessageBox MB_OK|MB_ICONSTOP "Unable to stop a running DeskBridge process (code $0). Please close DeskBridge (including any Administrator instance) and retry uninstall."
    Abort
  _ukill_ok:
  Sleep 350
  Delete "$DESKTOP\DeskBridge.lnk"
  Delete "$SMPROGRAMS\DeskBridge\DeskBridge.lnk"
  Delete "$SMPROGRAMS\DeskBridge\Uninstall DeskBridge.lnk"
  RMDir "$SMPROGRAMS\DeskBridge"

  DeleteRegKey HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\DeskBridge"
  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "DeskBridge"
  DeleteRegKey HKCU "Software\Classes\deskbridge"
  DeleteRegKey HKCU "Software\Classes\.deskbridge"
  DeleteRegKey HKCU "Software\Classes\DeskBridge.Session"
  DeleteRegKey HKCU "Software\DeskBridge"

  Delete "$INSTDIR\DeskBridge.exe"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir "$INSTDIR"
SectionEnd
