; Rustagon installer (NSIS 3)
; Build: makensis /INPUTCHARSET UTF8 /DVERSION=0.1.0 installer\rustagon.nsi
; Needs: target\release\rustagon.exe and target\release\rgn.exe

Unicode true
!include "MUI2.nsh"
!include "LogicLib.nsh"
!include "Sections.nsh"

!ifndef VERSION
  !define VERSION "0.1.0"
!endif
!define APPNAME "Rustagon"
!define UNINST_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\Rustagon"

Name "${APPNAME} ${VERSION}"
OutFile "..\dist\Rustagon-Setup-${VERSION}.exe"
InstallDir "C:\Rustagon"
InstallDirRegKey HKLM "Software\Rustagon" "InstallDir"
RequestExecutionLevel admin
SetCompressor /SOLID lzma
BrandingText "Rustagon ${VERSION}"
ShowInstDetails show

!define MUI_ICON "..\assets\rustagon.ico"
!define MUI_UNICON "..\assets\rustagon.ico"
!define MUI_ABORTWARNING
!define MUI_COMPONENTSPAGE_SMALLDESC
!define MUI_FINISHPAGE_RUN
!define MUI_FINISHPAGE_RUN_TEXT "Launch Rustagon"
; the installer runs as admin - start Rustagon as the normal user (through Explorer),
; otherwise PostgreSQL refuses to run and files get admin-only rights
!define MUI_FINISHPAGE_RUN_FUNCTION LaunchAsUser

!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

; Download $1 (URL) to $2 (file). Uses curl.exe (built into Windows 10 1803+), which is fast;
; falls back to PowerShell with the progress bar disabled (the progress bar makes
; Invoke-WebRequest extremely slow on Windows PowerShell 5.1).
Function DownloadFile
  Delete "$2"
  nsExec::ExecToLog '"$SYSDIR\curl.exe" -L -f -s -S --retry 3 --connect-timeout 30 -o "$2" "$1"'
  Pop $0
  ${If} $0 != "0"
  ${OrIfNot} ${FileExists} "$2"
    DetailPrint "curl.exe unavailable or failed ($0), trying PowerShell..."
    nsExec::ExecToLog `powershell -NoProfile -ExecutionPolicy Bypass -Command "$$ProgressPreference='SilentlyContinue'; [Net.ServicePointManager]::SecurityProtocol=[Net.SecurityProtocolType]::Tls12; Invoke-WebRequest -UseBasicParsing -Uri '$1' -OutFile '$2'"`
    Pop $0
  ${EndIf}
FunctionEnd

Section "Rustagon (required)" SecCore
  SectionIn RO
  SetOutPath "$INSTDIR"
  File "..\target\release\rustagon.exe"
  File "..\target\release\rgn.exe"
  File "..\README.md"
  CreateDirectory "$INSTDIR\www"
  CreateDirectory "$INSTDIR\bin"
  CreateDirectory "$INSTDIR\data"

  ; Let normal users write into the install folder (bin, data, www, logs...) - like Laragon
  DetailPrint "Setting folder permissions..."
  nsExec::ExecToLog 'icacls "$INSTDIR" /grant *S-1-5-32-545:(OI)(CI)M /T /Q'
  Pop $0

  CreateDirectory "$SMPROGRAMS\Rustagon"
  CreateShortCut "$SMPROGRAMS\Rustagon\Rustagon.lnk" "$INSTDIR\rustagon.exe"
  CreateShortCut "$SMPROGRAMS\Rustagon\www folder.lnk" "$INSTDIR\www"
  CreateShortCut "$SMPROGRAMS\Rustagon\Uninstall Rustagon.lnk" "$INSTDIR\uninstall.exe"

  WriteRegStr HKLM "Software\Rustagon" "InstallDir" "$INSTDIR"
  WriteUninstaller "$INSTDIR\uninstall.exe"
  WriteRegStr HKLM "${UNINST_KEY}" "DisplayName" "Rustagon"
  WriteRegStr HKLM "${UNINST_KEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKLM "${UNINST_KEY}" "Publisher" "Rustagon"
  WriteRegStr HKLM "${UNINST_KEY}" "DisplayIcon" "$INSTDIR\rustagon.exe"
  WriteRegStr HKLM "${UNINST_KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKLM "${UNINST_KEY}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegDWORD HKLM "${UNINST_KEY}" "NoModify" 1
  WriteRegDWORD HKLM "${UNINST_KEY}" "NoRepair" 1
SectionEnd

Section "Microsoft Visual C++ Runtime (required by PHP)" SecVC
  ; Skip when the x64 runtime is already installed
  SetRegView 64
  ReadRegDWORD $3 HKLM "SOFTWARE\Microsoft\VisualStudio\14.0\VC\Runtimes\x64" "Installed"
  ReadRegDWORD $4 HKLM "SOFTWARE\Microsoft\VisualStudio\14.0\VC\Runtimes\x64" "Minor"
  SetRegView 32
  ${If} $3 == "1"
  ${AndIf} $4 >= 50
    DetailPrint "Visual C++ Runtime already installed (14.$4) - skipping."
    Return
  ${EndIf}

  DetailPrint "Downloading Visual C++ Runtime x64 (about 25 MB)..."
  StrCpy $1 "https://aka.ms/vc14/vc_redist.x64.exe"
  StrCpy $2 "$TEMP\vc_redist.x64.exe"
  Call DownloadFile
  ${IfNot} ${FileExists} "$2"
    StrCpy $1 "https://aka.ms/vs/17/release/vc_redist.x64.exe"
    Call DownloadFile
  ${EndIf}
  ${If} ${FileExists} "$2"
    DetailPrint "Installing Visual C++ Runtime..."
    ExecWait '"$2" /install /quiet /norestart' $0
    DetailPrint "Visual C++ Runtime installer exit code: $0 (0 or 3010 = OK, 1638 = newer version present)"
    Delete "$2"
  ${Else}
    DetailPrint "Could not download the Visual C++ Runtime. Install it later from https://aka.ms/vc14/vc_redist.x64.exe"
  ${EndIf}
SectionEnd

!macro InstallPkg ID STEP
  DetailPrint "[${STEP}/7] Downloading ${ID}..."
  nsExec::ExecToLog '"$INSTDIR\rgn.exe" install ${ID}'
  Pop $0
  ${If} $0 != "0"
    DetailPrint "  ${ID} failed - you can retry later from Rustagon > Packages."
  ${EndIf}
!macroend

Section /o "Starter pack: PHP 8.4, Nginx, MariaDB 11.4, Composer, Adminer, Mailpit" SecStarter
  SetOutPath "$INSTDIR"
  DetailPrint "Downloading the starter pack from official sources (needs Internet)..."
  !insertmacro InstallPkg "cacert" 1
  !insertmacro InstallPkg "php-8.4" 2
  !insertmacro InstallPkg "nginx-stable" 3
  !insertmacro InstallPkg "mariadb-11.4" 4
  !insertmacro InstallPkg "composer" 5
  !insertmacro InstallPkg "adminer" 6
  !insertmacro InstallPkg "mailpit" 7
SectionEnd

Section /o "Go (latest stable)" SecGo
  SetOutPath "$INSTDIR"
  DetailPrint "Downloading Go from go.dev (about 80 MB)..."
  nsExec::ExecToLog '"$INSTDIR\rgn.exe" install go'
  Pop $0
  ${If} $0 != "0"
    DetailPrint "  Go failed - you can retry later from Rustagon > Packages."
  ${EndIf}
SectionEnd

Section /o "Add php, composer, go, node, psql... to PATH" SecPath
  DetailPrint "Adding $INSTDIR\bin\shims to PATH..."
  nsExec::ExecToLog '"$INSTDIR\rgn.exe" path-add'
  Pop $0
SectionEnd

Section "Desktop shortcut" SecDesktop
  CreateShortCut "$DESKTOP\Rustagon.lnk" "$INSTDIR\rustagon.exe"
SectionEnd

Section /o "Start with Windows" SecAutostart
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "Rustagon" '"$INSTDIR\rustagon.exe" --minimized'
SectionEnd

!insertmacro MUI_FUNCTION_DESCRIPTION_BEGIN
  !insertmacro MUI_DESCRIPTION_TEXT ${SecCore} "Rustagon app (GUI + rgn command line)."
  !insertmacro MUI_DESCRIPTION_TEXT ${SecVC} "Runtime required by PHP (PHP 8.6 needs version 14.50+). Unticked when already present."
  !insertmacro MUI_DESCRIPTION_TEXT ${SecStarter} "Optional: download a ready-made set. Leave it off to pick exactly what you want later in the Packages tab."
  !insertmacro MUI_DESCRIPTION_TEXT ${SecGo} "Go toolchain. Folders in www with a go.mod run as Go apps behind https://<name>.test."
  !insertmacro MUI_DESCRIPTION_TEXT ${SecPath} "Add bin\shims to your PATH so php/composer/go/node work in any terminal."
  !insertmacro MUI_DESCRIPTION_TEXT ${SecDesktop} "Create a Rustagon shortcut on the Desktop."
  !insertmacro MUI_DESCRIPTION_TEXT ${SecAutostart} "Start Rustagon (minimized to the tray) when you sign in."
!insertmacro MUI_FUNCTION_DESCRIPTION_END

Function LaunchAsUser
  Exec '"$WINDIR\explorer.exe" "$INSTDIR\rustagon.exe"'
FunctionEnd

Function .onInit
  ; Close a running Rustagon before overwriting it
  nsExec::Exec 'taskkill /IM rustagon.exe /F'
  Pop $0
  ; Nothing is installed by default: untick the VC++ runtime when a recent one is present
  SetRegView 64
  ReadRegDWORD $3 HKLM "SOFTWARE\Microsoft\VisualStudio\14.0\VC\Runtimes\x64" "Installed"
  ReadRegDWORD $4 HKLM "SOFTWARE\Microsoft\VisualStudio\14.0\VC\Runtimes\x64" "Minor"
  SetRegView 32
  ${If} $3 == "1"
  ${AndIf} $4 >= 50
    !insertmacro UnselectSection ${SecVC}
  ${EndIf}
FunctionEnd

Section "Uninstall"
  nsExec::Exec 'taskkill /IM rustagon.exe /F'
  Pop $0
  Delete "$INSTDIR\rustagon.exe"
  Delete "$INSTDIR\rgn.exe"
  Delete "$INSTDIR\README.md"
  Delete "$INSTDIR\uninstall.exe"
  RMDir /r "$INSTDIR\bin"
  RMDir /r "$INSTDIR\etc"
  RMDir /r "$INSTDIR\logs"
  RMDir /r "$INSTDIR\tmp"
  Delete "$INSTDIR\catalog.toml"
  Delete "$SMPROGRAMS\Rustagon\*.lnk"
  RMDir "$SMPROGRAMS\Rustagon"
  Delete "$DESKTOP\Rustagon.lnk"
  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "Rustagon"
  DeleteRegKey HKLM "${UNINST_KEY}"
  DeleteRegKey HKLM "Software\Rustagon"
  ; Keep www\, data\ (databases) and rustagon.toml so nothing is lost
  MessageBox MB_OK "Rustagon was removed. The www and data (databases) folders and rustagon.toml in $INSTDIR were kept - delete them manually if you no longer need them."
SectionEnd
