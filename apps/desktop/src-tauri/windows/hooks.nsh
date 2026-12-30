; NSIS installer hooks for Lubito AI Studio (ADR 0060).
;
; Renaming the product changed `productName`, and with it the install folder,
; the Start menu entry and the "Apps & features" entry. Without this hook an
; update from "Lokalomat AI Studio" would leave the old copy installed next to
; the new one. After the new files are in place the old copy is removed with
; its own uninstaller, silently. User data stays: the uninstaller deletes app
; data only when its checkbox is ticked, which never happens in silent mode,
; and the models and settings live in `Studio Lokalsi`, which no uninstaller
; touches.
;
; The same way it replaces the old paid edition "Lubito AI Studio Pro" (and its
; first name "Lokalomat Pro"), whose last update is this app (ADR 0075).

; Silently uninstall an earlier per-user install named OLDNAME, if there is one.
!macro LUBITO_REMOVE_OLD_INSTALL OLDNAME
  ; Remember the old shortcuts: the old uninstaller deletes them, and an update
  ; (/UPDATE, as the updater runs it) makes no new ones, so the user would be
  ; left with no shortcut at all. The new ones are made at the end.
  StrCpy $R5 0
  StrCpy $R6 0
  ${If} ${FileExists} "$SMPROGRAMS\${OLDNAME}.lnk"
    StrCpy $R5 1
  ${EndIf}
  ${If} ${FileExists} "$DESKTOP\${OLDNAME}.lnk"
    StrCpy $R6 1
  ${EndIf}
  StrCpy $R4 0
  ReadRegStr $R7 HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\${OLDNAME}" "UninstallString"
  ${If} $R7 != ""
    ; UninstallString is quoted: "C:\...\uninstall.exe".
    StrCpy $R8 $R7 1
    ${If} $R8 == '"'
      StrCpy $R7 $R7 "" 1
      StrCpy $R7 $R7 -1
    ${EndIf}
    ${GetParent} "$R7" $R8
    ${If} ${FileExists} "$R7"
      ${If} $R8 != $INSTDIR
        DetailPrint "Removing the earlier ${OLDNAME} from $R8"
        ${If} ${FileExists} "$R8\lokalomat-mcp.exe"
          StrCpy $R4 1
        ${EndIf}
        ; `_?=` makes the uninstaller run in place, so ExecWait really waits.
        ; No /UPDATE: the old uninstaller then removes its own shortcuts.
        ExecWait '"$R7" /S _?=$R8' $R9
        DetailPrint "Uninstaller of ${OLDNAME} finished with code $R9"
        ${If} $R9 = 0
          ; Run in place, the uninstaller leaves itself and its folder behind.
          Delete "$R7"
          RMDir "$R8"
          DeleteRegKey HKCU "Software\${MANUFACTURER}\${OLDNAME}"
          ; Programs connected through MCP (Claude Code...) start the bridge by its
          ; full path: leave a copy at the old place, so they keep working.
          ${If} $R4 = 1
          ${AndIf} ${FileExists} "$INSTDIR\lokalomat-mcp.exe"
            CreateDirectory "$R8"
            CopyFiles /SILENT "$INSTDIR\lokalomat-mcp.exe" "$R8\lokalomat-mcp.exe"
          ${EndIf}
        ${EndIf}
      ${EndIf}
    ${Else}
      ; The folder is already gone: drop the dead entries and shortcuts by hand.
      DetailPrint "Removing what is left of ${OLDNAME}"
      DeleteRegKey HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\${OLDNAME}"
      DeleteRegKey HKCU "Software\${MANUFACTURER}\${OLDNAME}"
      Delete "$SMPROGRAMS\${OLDNAME}.lnk"
      Delete "$DESKTOP\${OLDNAME}.lnk"
    ${EndIf}
  ${EndIf}
  ; Shortcuts the user had for the old copy are made again under the new name.
  ${If} $NoShortcutMode <> 1
    ${If} $R5 = 1
    ${AndIfNot} ${FileExists} "$SMPROGRAMS\${PRODUCTNAME}.lnk"
      CreateShortcut "$SMPROGRAMS\${PRODUCTNAME}.lnk" "$INSTDIR\${MAINBINARYNAME}.exe"
      !insertmacro SetLnkAppUserModelId "$SMPROGRAMS\${PRODUCTNAME}.lnk"
    ${EndIf}
    ${If} $R6 = 1
    ${AndIfNot} ${FileExists} "$DESKTOP\${PRODUCTNAME}.lnk"
      CreateShortcut "$DESKTOP\${PRODUCTNAME}.lnk" "$INSTDIR\${MAINBINARYNAME}.exe"
      !insertmacro SetLnkAppUserModelId "$DESKTOP\${PRODUCTNAME}.lnk"
    ${EndIf}
  ${EndIf}
!macroend

!macro NSIS_HOOK_POSTINSTALL
  !insertmacro LUBITO_REMOVE_OLD_INSTALL "Lokalomat AI Studio"
  !insertmacro LUBITO_REMOVE_OLD_INSTALL "Lokalomat Pro"
  !insertmacro LUBITO_REMOVE_OLD_INSTALL "Lubito AI Studio Pro"
!macroend
