; Embedded administrative worker. Only the Rust bootstrapper owns a visible setup UI.
Unicode true
ManifestDPIAware true
RequestExecutionLevel user
SetCompressor /SOLID lzma
SilentInstall silent
SilentUnInstall silent
!include "MUI2.nsh"
!include "LogicLib.nsh"
!include "WinVer.nsh"
!include "x64.nsh"
!include "FileFunc.nsh"

!define SERVICE "${APP_NAME} Service.exe"
!define REGISTRY_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\${APP_NAME}"
!define STAGE "Software\${APP_NAME}\Setup"
!define OLD "$PROGRAMFILES64\${APP_NAME}.previous"
Name "${APP_NAME}"
OutFile "${OUTPUT}"
InstallDir "$PROGRAMFILES64\${APP_NAME}"
BrandingText "${APP_NAME} ${DISPLAY_VERSION}"
AutoCloseWindow true
ShowInstDetails nevershow
ShowUninstDetails nevershow
VIProductVersion "${APP_VERSION}.0"
VIAddVersionKey "ProductName" "${APP_NAME}"
VIAddVersionKey "ProductVersion" "${DISPLAY_VERSION}"
VIAddVersionKey "FileVersion" "${APP_VERSION}.0"
VIAddVersionKey "FileDescription" "Обслуживание ${APP_NAME}"
VIAddVersionKey "LegalCopyright" ""
!define MUI_ICON "..\crates\app\assets\client.ico"
!define MUI_UNICON "..\crates\app\assets\app.ico"
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "Russian"
Var Session
Var Stage
Var WasInstalled
Var MovedData
Var PreviousVersion
Var LockHandle

!macro Progress value
  StrCpy $Stage ${value}
  WriteRegDWORD HKLM "${STAGE}" "$Session" $Stage
!macroend

Function .onInit
  ; The Rust parent elevates for installation. The uninstaller starts as the
  ; interactive user, and only its confirmed cleanup worker requests UAC.
  System::Call 'shell32::IsUserAnAdmin() i.r0'
  StrCmp $0 1 +3
    SetErrorLevel 17
    Abort
  SetRegView 64
  StrCpy $INSTDIR "$PROGRAMFILES64\${APP_NAME}"
  ${GetParameters} $0
  ${GetOptions} $0 "/session=" $Session
  System::Call 'kernel32::CreateMutexW(p0,i0,w "Global\ZZZvpn.Install.27C48D34") p.r0 ?e'
  Pop $1
  StrCpy $LockHandle $0
  ${If} $1 == 183
  ${OrIf} $0 == 0
    SetErrorLevel 18
    Abort
  ${EndIf}
  !insertmacro Progress 1
  ${IfNot} ${RunningX64}
  ${OrIfNot} ${AtLeastWin10}
    SetErrorLevel 10
    Abort
  ${EndIf}
FunctionEnd

Section
  SetShellVarContext all
  SetRegView 64
  StrCpy $WasInstalled 0
  StrCpy $MovedData 0
  ReadRegStr $PreviousVersion HKLM "${REGISTRY_KEY}" "DisplayVersion"
  IfFileExists "${OLD}\*.*" needsRecovery
  IfFileExists "$INSTDIR\${SERVICE}" existing
  IfFileExists "$INSTDIR\${APP_NAME}.exe" existing
  IfFileExists "$INSTDIR\Uninstall.exe" existing
  IfFileExists "$INSTDIR\.zzzvpn.install" existing
  IfFileExists "$INSTDIR\data\restore.json" existing
  IfFileExists "$INSTDIR\*.*" needsRecovery
  Goto prepare
existing:
  StrCpy $WasInstalled 1
  System::Call 'kernel32::OpenEventW(i 0x00100000, i0, w "Local\ZZZvpn.Show") p.r0'
  ${If} $0 != 0
    System::Call 'kernel32::CloseHandle(p r0)'
    SetErrorLevel 11
    Quit
  ${EndIf}
prepare:
  !insertmacro Progress 2
  ClearErrors
  SetOutPath "$EXEDIR\client"
  File /r "${FILES}\*.*"
  WriteUninstaller "$EXEDIR\client\Uninstall.exe"
  FileOpen $1 "$EXEDIR\client\.zzzvpn.install" w
  IfErrors fileError
  FileWrite $1 "ZZZvpn/27C48D34"
  FileClose $1
  IfErrors fileError
  SetOutPath "$EXEDIR"
  ClearErrors
  ExecWait '"$EXEDIR\client\${SERVICE}" verify-files' $0
  IfErrors fileError
  StrCmp $0 0 +2
    Goto fileError
  !insertmacro Progress 3
  ${If} $WasInstalled == 1
    ClearErrors
    ExecWait '"$EXEDIR\client\${SERVICE}" stop-update' $0
    IfErrors stopError
    StrCmp $0 0 +2
      Goto stopError
    ClearErrors
    ; The original service owns recovery. Never replace its executable
    ; while the encrypted write-ahead journal is still pending.
    IfFileExists "$INSTDIR\data\restore.json" pendingRecovery
    Rename "$INSTDIR" "${OLD}"
    IfErrors restartOld
  ${EndIf}
  ClearErrors
  Rename "$EXEDIR\client" "$INSTDIR"
  IfErrors restoreFolder
  IfFileExists "${OLD}\data\*.*" 0 install
  ClearErrors
  Rename "${OLD}\data" "$INSTDIR\data"
  IfErrors rollback
  StrCpy $MovedData 1
install:
  ClearErrors
  ExecWait '"$INSTDIR\${SERVICE}" install' $0
  IfErrors rollback
  StrCmp $0 0 +2
    Goto rollback
  !insertmacro Progress 4
  ClearErrors
  CreateShortcut "$SMPROGRAMS\${APP_NAME}.lnk" "$INSTDIR\${APP_NAME}.exe" "" "$INSTDIR\${APP_NAME}.exe" 0
  CreateShortcut "$DESKTOP\${APP_NAME}.lnk" "$INSTDIR\${APP_NAME}.exe" "" "$INSTDIR\${APP_NAME}.exe" 0
  WriteRegStr HKLM "${REGISTRY_KEY}" "DisplayName" "${APP_NAME}"
  WriteRegStr HKLM "${REGISTRY_KEY}" "DisplayVersion" "${DISPLAY_VERSION}"
  WriteRegStr HKLM "${REGISTRY_KEY}" "DisplayIcon" "$INSTDIR\${APP_NAME}.exe"
  WriteRegStr HKLM "${REGISTRY_KEY}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegDWORD HKLM "${REGISTRY_KEY}" "NoModify" 1
  WriteRegDWORD HKLM "${REGISTRY_KEY}" "NoRepair" 1
  IfErrors rollback
  !insertmacro Progress 5
  IfFileExists "$INSTDIR\${APP_NAME}.exe" 0 rollback
  IfFileExists "$INSTDIR\Uninstall.exe" 0 rollback
  IfFileExists "$DESKTOP\${APP_NAME}.lnk" 0 rollback
  IfFileExists "$SMPROGRAMS\${APP_NAME}.lnk" 0 rollback
  ClearErrors
  ExecWait '"$INSTDIR\${SERVICE}" verify-running' $0
  IfErrors rollback
  StrCmp $0 0 +2
    Goto rollback
  ${If} $WasInstalled == 1
    ; Remove only the previous verified application files. The data folder
    ; must have been moved and verified before this command can succeed.
    ExecWait '"$INSTDIR\${SERVICE}" retire-backup' $0
    IfErrors needsRecovery
    StrCmp $0 0 +2
      Goto needsRecovery
  ${EndIf}
  ; Repair only an existing registration. Never opt a user in during setup.
  ReadRegStr $0 HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "${APP_NAME}"
  StrCmp $0 "" +2
    WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "${APP_NAME}" '"$INSTDIR\${APP_NAME}.exe" --login'
  ; SHCNE_UPDATEITEM / SHCNF_PATHW. Refresh only the updated client and its links.
  System::Call 'shell32::SHChangeNotify(i 0x2000, i 0x0005, w "$INSTDIR\${APP_NAME}.exe", p 0)'
  System::Call 'shell32::SHChangeNotify(i 0x2000, i 0x0005, w "$SMPROGRAMS\${APP_NAME}.lnk", p 0)'
  System::Call 'shell32::SHChangeNotify(i 0x2000, i 0x0005, w "$DESKTOP\${APP_NAME}.lnk", p 0)'
  !insertmacro Progress 6
  SetErrorLevel 0
  Quit
rollback:
  ClearErrors
  ${If} $WasInstalled == 1
    ExecWait '"$INSTDIR\${SERVICE}" stop-update' $0
    IfErrors needsRecovery
    StrCmp $0 0 +2
      Goto needsRecovery
    ${If} $MovedData == 1
      ClearErrors
      Rename "$INSTDIR\data" "${OLD}\data"
      IfErrors needsRecovery
    ${EndIf}
    WriteRegStr HKLM "${REGISTRY_KEY}" "DisplayVersion" "$PreviousVersion"
  ${Else}
    ExecWait '"$INSTDIR\${SERVICE}" rollback-install' $0
    IfErrors needsRecovery
    StrCmp $0 0 +2
      Goto needsRecovery
    Delete "$SMPROGRAMS\${APP_NAME}.lnk"
    Delete "$DESKTOP\${APP_NAME}.lnk"
    DeleteRegKey HKLM "${REGISTRY_KEY}"
  ${EndIf}
  ClearErrors
  Rename "$INSTDIR" "$EXEDIR\client"
  IfErrors needsRecovery
restoreFolder:
  ${If} $WasInstalled == 1
    ClearErrors
    Rename "${OLD}" "$INSTDIR"
    IfErrors needsRecovery
    Goto restartOld
  ${EndIf}
  SetErrorLevel 14
  Quit
pendingRecovery:
  ; If recovery is still pending, return control to the installed service.
  ; Keep the original program tree and its journal together.
  ClearErrors
  ExecWait '"$INSTDIR\${SERVICE}" install' $0
  IfErrors needsRecovery
  StrCmp $0 0 +2
    Goto needsRecovery
  SetErrorLevel 38
  Quit
restartOld:
  ClearErrors
  ExecWait '"$INSTDIR\${SERVICE}" install' $0
  IfErrors needsRecovery
  StrCmp $0 0 +2
    Goto needsRecovery
  SetErrorLevel 15
  Quit
fileError:
  SetErrorLevel 12
  Quit
stopError:
  SetErrorLevel 13
  Quit
needsRecovery:
  SetErrorLevel 16
  Quit
SectionEnd

Section "Uninstall"
  ; NSIS runs its self-copy outside the installation directory. The same
  ; maintenance UI handles confirmation, elevation, progress and retries.
  InitPluginsDir
  SetOutPath "$PLUGINSDIR"
  ClearErrors
  File /oname=ZZZvpn-Remove.exe "${REMOVER}"
  IfErrors failed
  ExecWait '"$PLUGINSDIR\ZZZvpn-Remove.exe" --remove-ui' $0
  IfErrors failed
  SetErrorLevel $0
  Goto done
failed:
  MessageBox MB_ICONSTOP "Не удалось запустить удаление. Откройте установщик ZZZvpn." /SD IDOK
  SetErrorLevel 19
done:
SectionEnd
