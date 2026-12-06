Var MutiraRenameInPlace

!macro MutiraRetargetShortcut shortcut target
  System::Call 'kernel32::GetFileAttributesW(w "${shortcut}") i.r0'
  IntOp $0 $0 & 0x410 ; Directory and reparse point attributes
  ${If} $0 = 0
    !insertmacro IsShortcutTarget "${shortcut}" "$INSTDIR\jarvis.exe"
    Pop $0
    ${If} $0 = 1
      !insertmacro SetShortcutTarget "${shortcut}" "${target}"
    ${EndIf}
  ${EndIf}
!macroend

; The old installer never recorded its selected Start Menu folder. Retarget
; exact matches in place without following directory junctions or symlinks.
Function MutiraRetargetStartMenuLinks
  Exch $R0
  Push $R1
  Push $R2
  !insertmacro MutiraRetargetShortcut "$R0\Mutira.lnk" "$INSTDIR\Mutira.exe"
  ClearErrors
  FindFirst $R1 $R2 "$R0\*"
  ${IfNot} ${Errors}
    ${Do}
      ${If} $R2 != "."
      ${AndIf} $R2 != ".."
        System::Call 'kernel32::GetFileAttributesW(w "$R0\$R2") i.r0'
        IntOp $0 $0 & 0x410
        ${If} $0 = 0x10
          Push "$R0\$R2"
          Call MutiraRetargetStartMenuLinks
        ${EndIf}
      ${EndIf}
      ClearErrors
      FindNext $R1 $R2
    ${LoopUntil} ${Errors}
    FindClose $R1
  ${EndIf}
  ClearErrors
  Pop $R2
  Pop $R1
  Pop $R0
FunctionEnd

!macro NSIS_HOOK_PREINSTALL
  StrCpy $MutiraRenameInPlace 0
  ReadRegStr $0 SHCTX "${MANUPRODUCTKEY}" ""
  ReadRegStr $1 SHCTX "${UNINSTKEY}" "MainBinaryName"
  ${If} $0 == $INSTDIR
  ${AndIf} $1 == "jarvis.exe"
    StrCpy $MutiraRenameInPlace 1
    ${If} ${FileExists} "$INSTDIR\jarvis.exe"
      ; The stock check looks for the new binary name. Probe only the old
      ; executable at the registered path before replacing any bundle files.
      System::Call 'kernel32::CreateFileW(w "$INSTDIR\jarvis.exe", i 0x40000000, i 7, p 0, i 3, i 0x80, p 0) p.r0'
      ${If} $0 P= -1
        nsis_tauri_utils::StrReplace "$(appRunning)" "{{product_name}}" "${PRODUCTNAME}"
        Pop $0
        MessageBox MB_OK|MB_ICONSTOP "$0" /SD IDOK
        SetErrorLevel 2
        Abort
      ${EndIf}
      System::Call 'kernel32::CloseHandle(p r0) i'
    ${EndIf}
  ${EndIf}
!macroend

!macro MutiraMigrateStartMenuShortcut legacy
  System::Call 'kernel32::GetFileAttributesW(w "${legacy}") i.r0'
  IntOp $0 $0 & 0x410
  ${If} $0 = 0
    !insertmacro IsShortcutTarget "${legacy}" "$INSTDIR\jarvis.exe"
    Pop $0
    ${If} $0 = 1
      System::Call 'kernel32::GetFileAttributesW(w "$SMPROGRAMS\${STARTMENUFOLDER}\${PRODUCTNAME}.lnk") i.r0'
      ${If} $0 = -1
        CreateDirectory "$SMPROGRAMS\${STARTMENUFOLDER}"
        CreateShortcut "$SMPROGRAMS\${STARTMENUFOLDER}\${PRODUCTNAME}.lnk" "$INSTDIR\${MAINBINARYNAME}.exe"
        !insertmacro SetLnkAppUserModelId "$SMPROGRAMS\${STARTMENUFOLDER}\${PRODUCTNAME}.lnk"
        System::Call 'kernel32::GetFileAttributesW(w "$SMPROGRAMS\${STARTMENUFOLDER}\${PRODUCTNAME}.lnk") i.r0'
      ${EndIf}
      IntOp $0 $0 & 0x410
      ${If} $0 = 0
        !insertmacro IsShortcutTarget "$SMPROGRAMS\${STARTMENUFOLDER}\${PRODUCTNAME}.lnk" "$INSTDIR\${MAINBINARYNAME}.exe"
        Pop $0
        ${If} $0 = 1
          Delete "${legacy}"
          RMDir "$SMPROGRAMS\Jarvis"
        ${EndIf}
      ${EndIf}
    ${EndIf}
  ${EndIf}
!macroend

!macro NSIS_HOOK_POSTINSTALL
  ${If} $MutiraRenameInPlace = 1
    ; A previous shortcut is kept even if the reinstall skips creating one.
    !insertmacro MutiraRetargetShortcut "$DESKTOP\${PRODUCTNAME}.lnk" "$INSTDIR\${MAINBINARYNAME}.exe"
    System::Call 'kernel32::GetFileAttributesW(w "$SMPROGRAMS\Jarvis") i.r0'
    IntOp $0 $0 & 0x410
    ${If} $0 = 0x10
      System::Call 'kernel32::GetFileAttributesW(w "$SMPROGRAMS\${STARTMENUFOLDER}") i.r0'
      IntOp $1 $0 & 0x410
      ${If} $0 = -1
      ${OrIf} $1 = 0x10
        !insertmacro MutiraMigrateStartMenuShortcut "$SMPROGRAMS\Jarvis\Mutira.lnk"
        !insertmacro MutiraMigrateStartMenuShortcut "$SMPROGRAMS\Jarvis\Jarvis.lnk"
      ${EndIf}
    ${EndIf}
    Push "$SMPROGRAMS"
    Call MutiraRetargetStartMenuLinks
  ${EndIf}
!macroend

; The runtime registers its notification identity for development and installed builds.
; Keep the Mutira identity during updates and remove it on a full uninstall.
!macro NSIS_HOOK_POSTUNINSTALL
  ${If} $UpdateMode <> 1
    DeleteRegKey HKCU "Software\Classes\AppUserModelId\${BUNDLEID}"
  ${EndIf}
!macroend
