; The release and the older "Prototype" both use the prototype identifier.
; Development builds have the same executable name but a separate profile.
; Use the same lock as admission_lease.rs. GENERIC_READ + FILE_SHARE_READ |
; FILE_SHARE_DELETE lets a nested uninstaller participate, but conflicts with
; the batch's share_mode(0) in both directions. Never truncate a lock file.
Var JxlReleaseLock
Var JxlDevelopmentLock

!macro JxlGuardProfile id handle
  StrCpy ${handle} -1
  System::Call 'kernel32::GetFileAttributesW(w "$APPDATA\${id}") i.r7 ?e'
  Pop $8
  ${If} $7 = -1
    ; Don't initialize a missing profile. The application alone can attest
    ; that a first-run profile is fresh (recovered_registry.rs).
    ${If} $8 != 2
    ${AndIf} $8 != 3
      Goto jxl_busy
    ${EndIf}
  ${Else}
    IntOp $7 $7 & 0x410 ; DIRECTORY | REPARSE_POINT
    ${If} $7 != 16
      Goto jxl_busy
    ${EndIf}
    System::Call 'kernel32::CreateFileW(w "$APPDATA\${id}\batch-admission-v1.lock", i 0x80000000, i 5, p 0, i 4, i 0x00200000, p 0) p.r9'
    ${If} $9 = -1
      Goto jxl_busy
    ${EndIf}
    StrCpy ${handle} $9
    System::Call 'kernel32::GetFileAttributesW(w "$APPDATA\${id}\batch-admission-v1.lock") i.r7'
    IntOp $7 $7 & 0x410
    ${If} $7 != 0
      Goto jxl_busy
    ${EndIf}
  ${EndIf}
!macroend

!macro JxlGuardStart
  !if "${INSTALLMODE}" != "currentUser"
    !error "The batch guard requires a per-user installer"
  !endif
  Push $7
  Push $8
  Push $9
  jxl_again:
  StrCpy $JxlReleaseLock -1
  StrCpy $JxlDevelopmentLock -1
  !insertmacro JxlGuardProfile "${BUNDLEID}" $JxlReleaseLock
  !insertmacro JxlGuardProfile "com.creepios.jxlbatchconvert" $JxlDevelopmentLock

  nsis_tauri_utils::FindProcessCurrentUser "${MAINBINARYNAME}.exe"
  Pop $7
  ${If} $7 = 0
    ${If} $JxlReleaseLock = -1
      Goto jxl_busy
    ${EndIf}
    IfSilent jxl_stop
    StrCmp $PassiveMode 1 jxl_stop
    MessageBox MB_YESNO|MB_DEFBUTTON2|MB_ICONQUESTION "${PRODUCTNAME} is running. Force close all your running instances and continue? Unsaved changes may be lost." IDNO jxl_stop
    nsis_tauri_utils::KillProcessCurrentUser "${MAINBINARYNAME}.exe"
    Pop $7
    Sleep 500
    nsis_tauri_utils::FindProcessCurrentUser "${MAINBINARYNAME}.exe"
    Pop $7
    ${If} $7 = 0
      MessageBox MB_ICONSTOP "${PRODUCTNAME} is still running. Close it and try again."
      Goto jxl_stop
    ${EndIf}
  ${EndIf}
  Pop $9
  Pop $8
  Pop $7
  Goto jxl_ready

  jxl_busy:
    !insertmacro JxlGuardEnd
    IfSilent jxl_stop
    StrCmp $PassiveMode 1 jxl_stop
    MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "${PRODUCTNAME} has a batch or another operation in progress, or setup could not confirm it is idle. The app will stay open. Wait for the operation to finish, then select Retry." IDRETRY jxl_again
  jxl_stop:
    SetErrorLevel 1
    Quit
  jxl_ready:
!macroend

!macro JxlGuardEnd
  ${If} $JxlReleaseLock != -1
    System::Call 'kernel32::CloseHandle(p $JxlReleaseLock)'
  ${EndIf}
  ${If} $JxlDevelopmentLock != -1
    System::Call 'kernel32::CloseHandle(p $JxlDevelopmentLock)'
  ${EndIf}
!macroend
