; "Available before login" (docs/SERVICE.md) installs a service outside the app's folder. It goes with the app, which
; needs the administrator.
!macro NSIS_HOOK_PREUNINSTALL
  ${If} $UpdateMode <> 1
    ; "Prevent sleep" (docs/KEEP_AWAKE.md) changed what closing the lid does. The app may still run and hold it, so it
    ; is put back once the app is gone, with copies: its files and data go, too.
    ${If} ${FileExists} "$APPDATA\${BUNDLEID}\awake"
      InitPluginsDir
      CopyFiles /SILENT "$APPDATA\${BUNDLEID}\awake" "$PLUGINSDIR\awake"
      CopyFiles /SILENT "$INSTDIR\${MAINBINARYNAME}.exe" "$PLUGINSDIR\let-sleep.exe"
    ${EndIf}
    ; Only the user whose app the service belongs to can write here: another user's service stays.
    ClearErrors
    FileOpen $0 "$PROGRAMFILES64\RemoteControl Service\inbox\uninstall" w
    ${IfNot} ${Errors}
      FileClose $0
      DetailPrint "RemoteControlService"
      ExecShellWait "runas" "$INSTDIR\${MAINBINARYNAME}.exe" "--service-uninstall" SW_HIDE
      ${If} ${FileExists} "$PROGRAMFILES64\RemoteControl Service\install.json"
        Delete "$PROGRAMFILES64\RemoteControl Service\inbox\uninstall"
        ; Without the app nobody could turn it off any more.
        ${If} $LANGUAGE = 1031
          StrCpy $0 "RemoteControl ist noch vor der Anmeldung erreichbar. Zum Entfernen werden Administratorrechte benötigt. Bitte deinstallieren Sie es erneut."
        ${Else}
          StrCpy $0 "RemoteControl is still available before login. Removing that needs administrator rights. Please uninstall again."
        ${EndIf}
        MessageBox MB_OK|MB_ICONEXCLAMATION "$0" /SD IDOK
        Abort "$0"
      ${EndIf}
    ${EndIf}
  ${EndIf}
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  ${If} ${FileExists} "$PLUGINSDIR\let-sleep.exe"
    nsExec::Exec '"$PLUGINSDIR\let-sleep.exe" --let-sleep "$PLUGINSDIR"'
    Pop $0
    ${If} $0 = 0
      Delete "$APPDATA\${BUNDLEID}\awake"
    ${EndIf}
  ${EndIf}
!macroend
