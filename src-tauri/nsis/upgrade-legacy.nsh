!include "${__FILEDIR__}\batch-guard.nsh"

; Replace the former per-user Tauri prototype while preserving its app data.
; Only run the uninstaller at the known default location. A customized or
; inconsistent registration requires manual removal rather than guessing.
!macro NSIS_HOOK_PREINSTALL
  ReadRegStr $R0 HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\JXL Batch Convert Prototype" "UninstallString"
  ${If} $R0 != ""
    ${If} $R0 != '$\"$LOCALAPPDATA\JXL Batch Convert Prototype\uninstall.exe$\"'
      MessageBox MB_ICONSTOP "The earlier JXL Batch Convert Prototype is installed in a different location. Please uninstall it using Windows Installed Apps, then run this installer again. Your settings and images will be kept."
      Abort
    ${EndIf}
    IfFileExists "$LOCALAPPDATA\JXL Batch Convert Prototype\uninstall.exe" +3 0
      MessageBox MB_ICONSTOP "The earlier prototype uninstaller was not found. Please remove its entry using Windows Installed Apps before continuing."
      Abort
    ExecWait '$\"$LOCALAPPDATA\JXL Batch Convert Prototype\uninstall.exe$\" /S _?=$LOCALAPPDATA\JXL Batch Convert Prototype' $R1
    ${If} $R1 != 0
      MessageBox MB_ICONSTOP "The earlier prototype could not be removed. Close the app and try again."
      Abort
    ${EndIf}
    ReadRegStr $R0 HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\JXL Batch Convert Prototype" "UninstallString"
    ${If} $R0 != ""
      MessageBox MB_ICONSTOP "The earlier prototype still appears installed. Please remove it using Windows Installed Apps before continuing."
      Abort
    ${EndIf}
  ${EndIf}
!macroend
