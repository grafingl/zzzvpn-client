; Установщик в одно нажатие: без страниц с вопросами.

Unicode true
ManifestDPIAware true
RequestExecutionLevel admin
SetCompressor /SOLID lzma

!include "MUI2.nsh"
!include "WinVer.nsh"
!include "x64.nsh"

!define SERVICE "${APP_NAME} Service.exe"
!define REGISTRY_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\${APP_NAME}"

Name "${APP_NAME}"
OutFile "${OUTPUT}"
InstallDir "$PROGRAMFILES64\${APP_NAME}"
BrandingText "${APP_NAME} ${APP_VERSION}"
AutoCloseWindow true
ShowInstDetails nevershow
ShowUninstDetails nevershow

VIProductVersion "${APP_VERSION}.0"
VIAddVersionKey "ProductName" "${APP_NAME}"
VIAddVersionKey "ProductVersion" "${APP_VERSION}"
VIAddVersionKey "FileVersion" "${APP_VERSION}"
VIAddVersionKey "FileDescription" "Установка ${APP_NAME}"
VIAddVersionKey "LegalCopyright" ""

!define MUI_ICON "..\crates\app\assets\app.ico"
!define MUI_UNICON "..\crates\app\assets\app.ico"
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "Russian"

; Закрывает окно и останавливает службу. Служба сначала возвращает настройки Windows.
!macro StopProgram
  nsExec::Exec 'taskkill /F /IM "${APP_NAME}.exe"'
  Pop $0
  ${If} ${FileExists} "$INSTDIR\${SERVICE}"
    ExecWait '"$INSTDIR\${SERVICE}" uninstall' $0
  ${EndIf}
  ; Windows освобождает файлы не сразу после завершения программ.
  Sleep 1000
!macroend

Function .onInit
  ${IfNot} ${RunningX64}
  ${OrIfNot} ${AtLeastWin10}
    MessageBox MB_ICONSTOP "Нужна 64-разрядная Windows 10 или 11."
    Abort
  ${EndIf}
FunctionEnd

Section
  SetShellVarContext all
  SetRegView 64
  !insertmacro StopProgram

  SetOutPath "$INSTDIR"
  File /r "${FILES}\*.*"
  WriteUninstaller "$INSTDIR\Uninstall.exe"

  ExecWait '"$INSTDIR\${SERVICE}" install' $0
  ${If} $0 != 0
    MessageBox MB_ICONSTOP "Не удалось запустить службу ${APP_NAME}. Перезагрузите компьютер и запустите установку ещё раз."
    Abort
  ${EndIf}

  CreateShortcut "$SMPROGRAMS\${APP_NAME}.lnk" "$INSTDIR\${APP_NAME}.exe"
  CreateShortcut "$DESKTOP\${APP_NAME}.lnk" "$INSTDIR\${APP_NAME}.exe"

  WriteRegStr HKLM "${REGISTRY_KEY}" "DisplayName" "${APP_NAME}"
  WriteRegStr HKLM "${REGISTRY_KEY}" "DisplayVersion" "${APP_VERSION}"
  WriteRegStr HKLM "${REGISTRY_KEY}" "DisplayIcon" "$INSTDIR\${APP_NAME}.exe"
  WriteRegStr HKLM "${REGISTRY_KEY}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegDWORD HKLM "${REGISTRY_KEY}" "NoModify" 1
  WriteRegDWORD HKLM "${REGISTRY_KEY}" "NoRepair" 1
SectionEnd

Function .onInstSuccess
  ; Через Проводник: иначе окно унаследовало бы права администратора от установщика.
  IfSilent +2
    Exec '"$WINDIR\explorer.exe" "$INSTDIR\${APP_NAME}.exe"'
FunctionEnd

Section "Uninstall"
  SetShellVarContext all
  SetRegView 64
  !insertmacro StopProgram

  Delete "$SMPROGRAMS\${APP_NAME}.lnk"
  Delete "$DESKTOP\${APP_NAME}.lnk"
  RMDir /r "$INSTDIR"
  DeleteRegKey HKLM "${REGISTRY_KEY}"

  ; Список серверов с паролями.
  SetShellVarContext current
  RMDir /r "$LOCALAPPDATA\${APP_NAME}"
SectionEnd
