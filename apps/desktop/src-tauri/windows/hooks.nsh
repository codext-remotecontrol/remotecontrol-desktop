; "Available before login" (docs/SERVICE.md) installs a service outside the app's folder. It goes with the app, which
; needs the administrator.
!macro NSIS_HOOK_PREUNINSTALL
  ${If} $UpdateMode <> 1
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
