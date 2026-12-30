; IronPad per-user installer (NSIS)
!define APPNAME "IronPad"
!define APPID "IronPad.Document"
!define APPICON "$INSTDIR\file-icon.ico"
!define APP_EXE_ICON "$INSTDIR\ironpad.exe,0"
!ifndef OUTFILE
  !define OUTFILE "..\IronPad-Setup.exe"
!endif
!ifndef INSTALLDIR
  !define INSTALLDIR "$LOCALAPPDATA\Programs\IronPad"
!endif
Name "${APPNAME}"
OutFile "${OUTFILE}"
Icon "..\assets\icon.ico"
UninstallIcon "..\assets\icon.ico"
InstallDir "${INSTALLDIR}"
RequestExecutionLevel user
Page Directory
Page InstFiles

Section ""
  SetOutPath "$INSTDIR"
  File "..\target\release\ironpad.exe"
  File "..\assets\file-icon.ico"
  CreateDirectory "$SMPROGRAMS"
  CreateShortCut "$SMPROGRAMS\${APPNAME}.lnk" "$INSTDIR\ironpad.exe"

  ; Register IronPad as an optional handler and use the app icon for file types.
  ; Do not replace the user's existing Windows default app.
  WriteRegStr HKCU "Software\Classes\Applications\ironpad.exe\DefaultIcon" "" "${APPICON}"
  WriteRegStr HKCU "Software\Classes\Applications\ironpad.exe\shell\open\command" "" '"$INSTDIR\ironpad.exe" "%1"'
  WriteRegStr HKCU "Software\Classes\${APPID}" "" "IronPad Document"
  WriteRegStr HKCU "Software\Classes\${APPID}\DefaultIcon" "" "${APPICON}"
  WriteRegStr HKCU "Software\Classes\${APPID}\shell\open\command" "" '"$INSTDIR\ironpad.exe" "%1"'

  ; Text/source formats recognized by the app. OpenWithProgids is non-default.
  !macro RegisterOpenWith EXT
    WriteRegStr HKCU "Software\Classes\${EXT}\OpenWithProgids" "${APPID}" ""
  !macroend
  !insertmacro RegisterOpenWith ".txt"
  !insertmacro RegisterOpenWith ".md"
  !insertmacro RegisterOpenWith ".rs"
  !insertmacro RegisterOpenWith ".py"
  !insertmacro RegisterOpenWith ".js"
  !insertmacro RegisterOpenWith ".mjs"
  !insertmacro RegisterOpenWith ".ts"
  !insertmacro RegisterOpenWith ".tsx"
  !insertmacro RegisterOpenWith ".json"
  !insertmacro RegisterOpenWith ".toml"
  !insertmacro RegisterOpenWith ".yaml"
  !insertmacro RegisterOpenWith ".yml"
  !insertmacro RegisterOpenWith ".html"
  !insertmacro RegisterOpenWith ".htm"
  !insertmacro RegisterOpenWith ".css"
  !insertmacro RegisterOpenWith ".c"
  !insertmacro RegisterOpenWith ".h"
  !insertmacro RegisterOpenWith ".cpp"
  !insertmacro RegisterOpenWith ".cc"
  !insertmacro RegisterOpenWith ".hpp"
  !insertmacro RegisterOpenWith ".kt"
  !insertmacro RegisterOpenWith ".kts"
  !insertmacro RegisterOpenWith ".java"
  !insertmacro RegisterOpenWith ".sh"
  !insertmacro RegisterOpenWith ".bash"
  !insertmacro RegisterOpenWith ".ps1"
  !insertmacro RegisterOpenWith ".xml"
  !insertmacro RegisterOpenWith ".sql"
  WriteUninstaller "$INSTDIR\uninstall.exe"
SectionEnd

!macro UnregisterOpenWith EXT
  DeleteRegValue HKCU "Software\Classes\${EXT}\OpenWithProgids" "${APPID}"
!macroend

Section "Uninstall"
  !insertmacro UnregisterOpenWith ".txt"
  !insertmacro UnregisterOpenWith ".md"
  !insertmacro UnregisterOpenWith ".rs"
  !insertmacro UnregisterOpenWith ".py"
  !insertmacro UnregisterOpenWith ".js"
  !insertmacro UnregisterOpenWith ".mjs"
  !insertmacro UnregisterOpenWith ".ts"
  !insertmacro UnregisterOpenWith ".tsx"
  !insertmacro UnregisterOpenWith ".json"
  !insertmacro UnregisterOpenWith ".toml"
  !insertmacro UnregisterOpenWith ".yaml"
  !insertmacro UnregisterOpenWith ".yml"
  !insertmacro UnregisterOpenWith ".html"
  !insertmacro UnregisterOpenWith ".htm"
  !insertmacro UnregisterOpenWith ".css"
  !insertmacro UnregisterOpenWith ".c"
  !insertmacro UnregisterOpenWith ".h"
  !insertmacro UnregisterOpenWith ".cpp"
  !insertmacro UnregisterOpenWith ".cc"
  !insertmacro UnregisterOpenWith ".hpp"
  !insertmacro UnregisterOpenWith ".kt"
  !insertmacro UnregisterOpenWith ".kts"
  !insertmacro UnregisterOpenWith ".java"
  !insertmacro UnregisterOpenWith ".sh"
  !insertmacro UnregisterOpenWith ".bash"
  !insertmacro UnregisterOpenWith ".ps1"
  !insertmacro UnregisterOpenWith ".xml"
  !insertmacro UnregisterOpenWith ".sql"
  DeleteRegKey HKCU "Software\Classes\${APPID}"
  DeleteRegKey HKCU "Software\Classes\Applications\ironpad.exe"
  Delete "$INSTDIR\ironpad.exe"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\${APPNAME}.lnk"
SectionEnd
