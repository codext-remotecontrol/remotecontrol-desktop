; The parts of Tauri's installer template (tauri-bundler, installer.nsi) that the hooks of the app depend on.
Unicode true
!include MUI2.nsh
!include FileFunc.nsh
!include LogicLib.nsh
!include x64.nsh
!include "${HOOKS}"
!define MAINBINARYNAME "remotecontrol"
!define BUNDLEID "RemoteControlHooks.test"
Name "Hooks"
OutFile "${OUT}"
InstallDir "$LOCALAPPDATA\RemoteControlHooks"
RequestExecutionLevel user
Var UpdateMode
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"
!insertmacro MUI_LANGUAGE "German"

Function un.onInit
  ${GetOptions} $CMDLINE "/UPDATE" $UpdateMode
  ${IfNot} ${Errors}
    StrCpy $UpdateMode 1
  ${EndIf}
FunctionEnd

Section
  SetOutPath $INSTDIR
  File "/oname=${MAINBINARYNAME}.exe" "${PROBE}"
  WriteUninstaller "$INSTDIR\uninstall.exe"
SectionEnd

Section Uninstall
  !ifmacrodef NSIS_HOOK_PREUNINSTALL
    !insertmacro NSIS_HOOK_PREUNINSTALL
  !endif
  Delete "$INSTDIR\${MAINBINARYNAME}.exe"
  Delete "$INSTDIR\uninstall.exe"
  SetOutPath $TEMP
  RMDir "$INSTDIR"
  RMDir /r "$APPDATA\${BUNDLEID}"
  !ifmacrodef NSIS_HOOK_POSTUNINSTALL
    !insertmacro NSIS_HOOK_POSTUNINSTALL
  !endif
SectionEnd
