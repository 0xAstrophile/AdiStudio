; AdiStudio - per-user Windows installer
Unicode True
RequestExecutionLevel user
SetCompressor /SOLID lzma

!define APP_NAME "AdiStudio"
!define APP_VERSION "1.0.52"
!define APP_EXE "AdiStudio.exe"
!define APP_ICON "adistudio.ico"
!ifndef APP_SOURCE_EXE
  !define APP_SOURCE_EXE "..\..\target\x86_64-pc-windows-msvc\release\AdiStudio.exe"
!endif
!ifndef APP_VSTHOST_EXE
  !define APP_VSTHOST_EXE "..\..\target\x86_64-pc-windows-msvc\release\AdiStudio-VstHost.exe"
!endif
!ifndef APP_LIVECORE_EXE
  !define APP_LIVECORE_EXE "..\..\target\x86_64-pc-windows-msvc\release\AdiStudio-LiveCore.exe"
!endif
!ifndef APP_VCAM_DLL
  !define APP_VCAM_DLL "..\..\vcam\target\x86_64-pc-windows-msvc\release\adistudio_vcam.dll"
!endif
!define UNINSTALL_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\AdiStudio"

Name "${APP_NAME}"
!ifndef APP_OUTFILE
  !define APP_OUTFILE "..\..\AdiStudio-Setup.exe"
!endif
OutFile "${APP_OUTFILE}"
InstallDir "$LOCALAPPDATA\Programs\AdiStudio"
InstallDirRegKey HKCU "Software\AdiStudio" "InstallDir"
BrandingText "${APP_NAME} ${APP_VERSION}"

!include "MUI2.nsh"
!include "LogicLib.nsh"
!include "x64.nsh"

!define MUI_ICON "${APP_ICON}"
!define MUI_UNICON "${APP_ICON}"
!define MUI_ABORTWARNING
!define MUI_FINISHPAGE_RUN "$INSTDIR\${APP_EXE}"
!define MUI_FINISHPAGE_RUN_TEXT "Open AdiStudio now"

!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_LICENSE "LICENSE.txt"
!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_UNPAGE_FINISH
!insertmacro MUI_LANGUAGE "English"
!insertmacro MUI_LANGUAGE "Indonesian"

VIProductVersion "1.0.52.0"
VIAddVersionKey "ProductName" "${APP_NAME}"
VIAddVersionKey "CompanyName" "AdiStudio"
VIAddVersionKey "FileDescription" "${APP_NAME} Setup"
VIAddVersionKey "FileVersion" "${APP_VERSION}"
VIAddVersionKey "ProductVersion" "${APP_VERSION}"
VIAddVersionKey "LegalCopyright" "MIT OR Apache-2.0"
!ifndef APP_ORIGINAL_FILENAME
  !define APP_ORIGINAL_FILENAME "AdiStudio-Setup.exe"
!endif
VIAddVersionKey "OriginalFilename" "${APP_ORIGINAL_FILENAME}"

Function .onInit
  ${Unless} ${RunningX64}
    MessageBox MB_ICONSTOP|MB_OK "AdiStudio requires 64-bit Windows."
    Abort
  ${EndUnless}
FunctionEnd

; Close every process running from the install folder (AdiStudio.exe,
; AdiStudio-VstHost.exe, scrcpy\adb.exe, scrcpy\scrcpy.exe, ...) before
; overwriting/deleting files. The adb server outlives AdiStudio and locks
; scrcpy\AdbWinApi.dll, which used to abort updates with
; "Error opening file for writing". Only processes whose executable is
; inside $INSTDIR are touched; another app's adb/scrcpy is left alone.
; Aborts (before any file is written) if a process refuses to close.
!macro CloseAdiStudioProcesses un
Function ${un}CloseAdiStudioProcesses
  InitPluginsDir
  SetOutPath "$PLUGINSDIR"
  File "close-adistudio-processes.ps1"
  retry_close:
  ClearErrors
  ExecWait 'powershell.exe -NoProfile -NonInteractive -ExecutionPolicy Bypass -WindowStyle Hidden -File "$PLUGINSDIR\close-adistudio-processes.ps1" -InstallDir "$INSTDIR"' $0
  IfErrors close_failed
  StrCmp $0 "0" close_done
  close_failed:
  MessageBox MB_ICONEXCLAMATION|MB_RETRYCANCEL "AdiStudio or one of its helpers (adb/scrcpy) is still running from $INSTDIR and its files cannot be replaced.$\r$\n$\r$\nClose AdiStudio completely, then click Retry. Click Cancel to stop without changing anything." IDRETRY retry_close
  Abort
  close_done:
FunctionEnd
!macroend
!insertmacro CloseAdiStudioProcesses ""
!insertmacro CloseAdiStudioProcesses "un."

Section "AdiStudio" SecMain
  SectionIn RO
  ; Close the previous copy and its helpers before writing any file
  Call CloseAdiStudioProcesses
  SetOverwrite on
  SetOutPath "$INSTDIR"
  File "/oname=${APP_EXE}" "${APP_SOURCE_EXE}"
  File "${APP_VSTHOST_EXE}"
  File "${APP_VCAM_DLL}"
  SetOutPath "$INSTDIR\scrcpy"
  File /r "..\scrcpy\*.*"
  SetOutPath "$INSTDIR"
  File "${APP_ICON}"
  File "LICENSE.txt"
  File "..\..\THIRD_PARTY_NOTICES.md"
  File "..\..\README.md"
  WriteUninstaller "$INSTDIR\Uninstall.exe"
  CreateShortcut "$DESKTOP\AdiStudio.lnk" "$INSTDIR\${APP_EXE}" "" "$INSTDIR\${APP_ICON}"
  CreateDirectory "$SMPROGRAMS\AdiStudio"
  CreateShortcut "$SMPROGRAMS\AdiStudio\AdiStudio.lnk" "$INSTDIR\${APP_EXE}" "" "$INSTDIR\${APP_ICON}"
  CreateShortcut "$SMPROGRAMS\AdiStudio\Uninstall AdiStudio.lnk" "$INSTDIR\Uninstall.exe"
  WriteRegStr HKCU "Software\AdiStudio" "InstallDir" "$INSTDIR"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayName" "AdiStudio"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayVersion" "${APP_VERSION}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "Publisher" "AdiStudio"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayIcon" "$INSTDIR\${APP_ICON}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "UninstallString" "$INSTDIR\Uninstall.exe"
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoRepair" 1
SectionEnd

Section "TikTok LIVE core engine (AdiStudio native)" SecLiveCore
  ; AdiStudio's own clean-room LIVE core engine helper: owns
  ; the pre-LIVE push-endpoint probe in Manage Broadcast.
  ; Never ByteDance MediaSDK. Unchecking it keeps every
  ; existing LIVE method working (in-app probe fallback).
  SetOutPath "$INSTDIR"
  File "${APP_LIVECORE_EXE}"
SectionEnd

Section "Virtual Camera (Windows 11)" SecVCam
  ; Register COM media source under HKLM (needs admin approval once)
  ExecShell "runas" "regsvr32.exe" '/s "$INSTDIR\adistudio_vcam.dll"'
SectionEnd

Section "Uninstall"
  Call un.CloseAdiStudioProcesses
  Delete "$DESKTOP\AdiStudio.lnk"
  Delete "$SMPROGRAMS\AdiStudio\AdiStudio.lnk"
  Delete "$SMPROGRAMS\AdiStudio\Uninstall AdiStudio.lnk"
  RMDir "$SMPROGRAMS\AdiStudio"
  ExecShell "runas" "regsvr32.exe" '/s /u "$INSTDIR\adistudio_vcam.dll"'
  Sleep 500
  RMDir /r "$INSTDIR\scrcpy"
  Delete "$INSTDIR\adistudio_vcam.dll"
  Delete "$INSTDIR\AdiStudio-LiveCore.exe"
  Delete "$INSTDIR\AdiStudio-VstHost.exe"
  Delete "$INSTDIR\${APP_EXE}"
  Delete "$INSTDIR\${APP_ICON}"
  Delete "$INSTDIR\LICENSE.txt"
  Delete "$INSTDIR\THIRD_PARTY_NOTICES.md"
  Delete "$INSTDIR\README.md"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir "$INSTDIR"
  DeleteRegKey HKCU "${UNINSTALL_KEY}"
  DeleteRegKey HKCU "Software\AdiStudio"
  MessageBox MB_OK "AdiStudio has been removed. Your profile in %APPDATA%\AdiStudio was kept."
SectionEnd
