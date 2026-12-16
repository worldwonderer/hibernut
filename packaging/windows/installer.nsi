; hibernut Windows installer (per-user, no admin rights needed).
; makensis /DVERSION=0.1.0 /DSRC=<folder with exes> /DOUT=<setup.exe> installer.nsi

Unicode true
!include "MUI2.nsh"

!ifndef VERSION
  !define VERSION "0.0.0"
!endif
Name "hibernut"
OutFile "${OUT}"
InstallDir "$LOCALAPPDATA\Programs\hibernut"
RequestExecutionLevel user
SetCompressor /SOLID lzma
!define UNINST "Software\Microsoft\Windows\CurrentVersion\Uninstall\hibernut"

!define MUI_ICON "..\hibernut.ico"
!define MUI_UNICON "..\hibernut.ico"
!define MUI_FINISHPAGE_RUN "$INSTDIR\hibernut-desktop.exe"
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"
!insertmacro MUI_LANGUAGE "SimpChinese"

VIProductVersion "${VERSION}.0"
VIAddVersionKey /LANG=${LANG_ENGLISH} "ProductName" "hibernut"
VIAddVersionKey /LANG=${LANG_ENGLISH} "FileDescription" "hibernut installer"
VIAddVersionKey /LANG=${LANG_ENGLISH} "FileVersion" "${VERSION}"
VIAddVersionKey /LANG=${LANG_ENGLISH} "LegalCopyright" "MIT License"

Section "Install"
  ; Stop a running copy so its files can be replaced.
  nsExec::Exec 'taskkill /F /IM hibernut-desktop.exe'
  Sleep 500
  SetOutPath "$INSTDIR"
  File "${SRC}\hibernut-desktop.exe"
  File "${SRC}\hibernut.exe"
  File "${SRC}\LICENSE"
  WriteUninstaller "$INSTDIR\uninstall.exe"
  CreateShortcut "$SMPROGRAMS\hibernut.lnk" "$INSTDIR\hibernut-desktop.exe"
  ; Make the `hibernut` command available in new terminals.
  nsExec::Exec `powershell -NoProfile -Command "$$d='$INSTDIR'; $$p=[Environment]::GetEnvironmentVariable('Path','User'); if (-not $$p) { $$p='' }; if (-not (($$p -split ';') -contains $$d)) { [Environment]::SetEnvironmentVariable('Path', (($$p.TrimEnd(';') + ';' + $$d).TrimStart(';')), 'User') }"`
  WriteRegStr HKCU "${UNINST}" "DisplayName" "hibernut"
  WriteRegStr HKCU "${UNINST}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINST}" "Publisher" "hibernut"
  WriteRegStr HKCU "${UNINST}" "URLInfoAbout" "https://hibernut.com"
  WriteRegStr HKCU "${UNINST}" "DisplayIcon" "$INSTDIR\hibernut-desktop.exe"
  WriteRegStr HKCU "${UNINST}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINST}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegStr HKCU "${UNINST}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
  WriteRegDWORD HKCU "${UNINST}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINST}" "NoRepair" 1
SectionEnd

Section "Uninstall"
  nsExec::Exec 'taskkill /F /IM hibernut-desktop.exe'
  Sleep 500
  Delete "$INSTDIR\hibernut-desktop.exe"
  Delete "$INSTDIR\hibernut.exe"
  Delete "$INSTDIR\LICENSE"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\hibernut.lnk"
  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "hibernut"
  nsExec::Exec `powershell -NoProfile -Command "$$d='$INSTDIR'; $$p=[Environment]::GetEnvironmentVariable('Path','User'); if ($$p) { [Environment]::SetEnvironmentVariable('Path', ((($$p -split ';') | Where-Object { $$_ -and $$_ -ne $$d }) -join ';'), 'User') }"`
  DeleteRegKey HKCU "${UNINST}"
  ; Backups and settings in %APPDATA% are kept on purpose.
SectionEnd
