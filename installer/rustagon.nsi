; Bộ cài Rustagon (NSIS 3) — build: makensis /DVERSION=0.1.0 installer\rustagon.nsi
; Cần có sẵn: target\release\rustagon.exe, target\release\rgn.exe

Unicode true
!include "MUI2.nsh"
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

!define MUI_ICON "..\assets\rustagon.ico"
!define MUI_UNICON "..\assets\rustagon.ico"
!define MUI_ABORTWARNING
!define MUI_COMPONENTSPAGE_SMALLDESC
!define MUI_FINISHPAGE_RUN "$INSTDIR\rustagon.exe"
!define MUI_FINISHPAGE_RUN_TEXT "Mở Rustagon"

!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "Vietnamese"

Section "Rustagon (bắt buộc)" SecCore
  SectionIn RO
  SetOutPath "$INSTDIR"
  File "..\target\release\rustagon.exe"
  File "..\target\release\rgn.exe"
  File "..\README.md"
  CreateDirectory "$INSTDIR\www"
  CreateDirectory "$INSTDIR\bin"
  CreateDirectory "$INSTDIR\data"

  ; Cho user thường ghi vào thư mục cài (bin/, data/, www/, logs/ ...) — giống Laragon
  nsExec::ExecToLog 'icacls "$INSTDIR" /grant *S-1-5-32-545:(OI)(CI)M /T /Q'

  CreateDirectory "$SMPROGRAMS\Rustagon"
  CreateShortCut "$SMPROGRAMS\Rustagon\Rustagon.lnk" "$INSTDIR\rustagon.exe"
  CreateShortCut "$SMPROGRAMS\Rustagon\Thư mục www.lnk" "$INSTDIR\www"
  CreateShortCut "$SMPROGRAMS\Rustagon\Gỡ Rustagon.lnk" "$INSTDIR\uninstall.exe"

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

Section "Microsoft Visual C++ Redistributable (PHP/Apache cần)" SecVC
  DetailPrint "Tải Visual C++ Redistributable x64…"
  nsExec::ExecToLog 'powershell -NoProfile -ExecutionPolicy Bypass -Command "try { Invoke-WebRequest -UseBasicParsing -Uri https://aka.ms/vc14/vc_redist.x64.exe -OutFile $\"$TEMP\vc_redist.x64.exe$\" } catch { Invoke-WebRequest -UseBasicParsing -Uri https://aka.ms/vs/17/release/vc_redist.x64.exe -OutFile $\"$TEMP\vc_redist.x64.exe$\" }"'
  IfFileExists "$TEMP\vc_redist.x64.exe" 0 +3
    ExecWait '"$TEMP\vc_redist.x64.exe" /install /quiet /norestart'
    Delete "$TEMP\vc_redist.x64.exe"
SectionEnd

Section "Tải bộ khởi đầu: PHP 8.4, Nginx, MariaDB 11.4, Composer, Adminer, Mailpit" SecStarter
  DetailPrint "Đang tải các gói (cần Internet, có thể mất vài phút)…"
  SetOutPath "$INSTDIR"
  nsExec::ExecToLog '"$INSTDIR\rgn.exe" install cacert php-8.4 nginx-stable mariadb-11.4 composer adminer mailpit'
  Pop $0
  StrCmp $0 "0" +2
    DetailPrint "Một số gói tải lỗi — mở Rustagon > tab Gói để tải lại."
SectionEnd

Section "Thêm php, composer, node, mysql… vào PATH" SecPath
  nsExec::ExecToLog '"$INSTDIR\rgn.exe" path-add'
SectionEnd

Section "Shortcut ngoài Desktop" SecDesktop
  CreateShortCut "$DESKTOP\Rustagon.lnk" "$INSTDIR\rustagon.exe"
SectionEnd

Section /o "Chạy cùng Windows" SecAutostart
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "Rustagon" '"$INSTDIR\rustagon.exe" --minimized'
SectionEnd

LangString DESC_Core ${LANG_VIETNAMESE} "Ứng dụng Rustagon (GUI + CLI rgn)."
LangString DESC_VC ${LANG_VIETNAMESE} "Thư viện runtime bắt buộc cho PHP và Apache trên Windows. Bỏ chọn nếu máy đã có."
LangString DESC_Starter ${LANG_VIETNAMESE} "Tải sẵn các thành phần mới nhất từ nguồn chính thức để dùng được ngay."
LangString DESC_Path ${LANG_VIETNAMESE} "Thêm $INSTDIR\bin\shims vào PATH: gõ php/composer/node ở mọi terminal."
LangString DESC_Desktop ${LANG_VIETNAMESE} "Tạo shortcut Rustagon ngoài Desktop."
LangString DESC_Autostart ${LANG_VIETNAMESE} "Khởi động Rustagon (thu nhỏ dưới khay) khi đăng nhập Windows."
!insertmacro MUI_FUNCTION_DESCRIPTION_BEGIN
  !insertmacro MUI_DESCRIPTION_TEXT ${SecCore} $(DESC_Core)
  !insertmacro MUI_DESCRIPTION_TEXT ${SecVC} $(DESC_VC)
  !insertmacro MUI_DESCRIPTION_TEXT ${SecStarter} $(DESC_Starter)
  !insertmacro MUI_DESCRIPTION_TEXT ${SecPath} $(DESC_Path)
  !insertmacro MUI_DESCRIPTION_TEXT ${SecDesktop} $(DESC_Desktop)
  !insertmacro MUI_DESCRIPTION_TEXT ${SecAutostart} $(DESC_Autostart)
!insertmacro MUI_FUNCTION_DESCRIPTION_END

Function .onInit
  ; Đóng Rustagon đang chạy (nếu có) trước khi ghi đè
  nsExec::Exec 'taskkill /IM rustagon.exe /F'
FunctionEnd

Section "Uninstall"
  nsExec::Exec 'taskkill /IM rustagon.exe /F'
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
  ; Giữ lại www\, data\ (database) và rustagon.toml để không mất dữ liệu
  MessageBox MB_OK "Đã gỡ Rustagon. Thư mục www, data (database) và rustagon.toml trong $INSTDIR được giữ lại — xoá tay nếu không cần."
SectionEnd
