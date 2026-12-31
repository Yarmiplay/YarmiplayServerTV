; Installer hooks for the NSIS setup (Tauri calls these for a normal install and for /S).
; This test build installs next to YarmiplayServerTV. It must not uninstall that
; product, stop its process, or delete %APPDATA%\Yarmiplay or %LOCALAPPDATA%\Yarmiplay.

Var YarmiBanner
Var YarmiBitmap

; Captured at include time. Inside a macro, ${__FILEDIR__} is the generated script's folder.
!define HOOK_FILE_DIR "${__FILEDIR__}"

!macro NSIS_HOOK_PREINSTALL
  StrCpy $YarmiBanner 0
  StrCpy $YarmiBitmap 0
  ; Silent installs (the updater passes /S) have no wizard page. Show a small window instead.
  IfSilent 0 yarmi_after_banner
  InitPluginsDir
  File /oname=$PLUGINSDIR\comfyplay-installer-progress.bmp "${HOOK_FILE_DIR}\installer-progress.bmp"
  Call YarmiShowBanner
yarmi_after_banner:
!macroend

!macro NSIS_HOOK_POSTINSTALL
  Call YarmiHideBanner
  ; Do not create a Run key. If one already exists, point it at this install.
  ; Do not touch StartupApproved, so a Task Manager disable stays disabled.
  Call YarmiRefreshAutostart
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  ; Full uninstall only. An /UPDATE pass must keep the Run value so the
  ; following install can rewrite it to the new folder.
  StrCmp $UpdateMode 1 yarmi_keep_autostart_on_update
  ; NSIS uninstall sections can only call functions whose names start with un.
  Call un.YarmiRemoveAutostart
yarmi_keep_autostart_on_update:
!macroend

; If HKCU or HKLM already has our Run value, rewrite it to this install's exe.
Function YarmiRefreshAutostart
  ReadRegStr $0 HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "${PRODUCTNAME}"
  StrCmp $0 "" yarmi_refresh_hklm
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "${PRODUCTNAME}" '"$INSTDIR\${MAINBINARYNAME}.exe" --minimized'
yarmi_refresh_hklm:
  ReadRegStr $0 HKLM "Software\Microsoft\Windows\CurrentVersion\Run" "${PRODUCTNAME}"
  StrCmp $0 "" yarmi_refresh_done
  ClearErrors
  WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Run" "${PRODUCTNAME}" '"$INSTDIR\${MAINBINARYNAME}.exe" --minimized'
yarmi_refresh_done:
FunctionEnd

Function un.YarmiRemoveAutostart
  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "${PRODUCTNAME}"
  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run" "${PRODUCTNAME}"
  DeleteRegValue HKLM "Software\Microsoft\Windows\CurrentVersion\Run" "${PRODUCTNAME}"
  DeleteRegValue HKLM "Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run" "${PRODUCTNAME}"
FunctionEnd

; Overlap 4 banner: installer-progress.bmp, 440x150. The bitmap is what the
; static control repaints; a one-shot DrawText on the window itself is erased.
Function YarmiShowBanner
  ; LR_LOADFROMFILE | LR_CREATEDIBSECTION. The BMP is extracted beside the hook.
  System::Call 'user32::LoadImage(i 0, t "$PLUGINSDIR\comfyplay-installer-progress.bmp", i 0, i 440, i 150, i 0x2010) i.s'
  Pop $YarmiBitmap
  IntCmp $YarmiBitmap 0 yarmi_banner_done
  ; WS_EX_TOPMOST|WS_EX_TOOLWINDOW, and WS_POPUP|WS_VISIBLE|WS_BORDER|SS_BITMAP.
  System::Call 'user32::CreateWindowEx(i 0x88, t "Static", t "", i 0x9080000E, i 0, i 0, i 440, i 150, i 0, i 0, i 0, i 0) i.s'
  Pop $YarmiBanner
  IntCmp $YarmiBanner 0 yarmi_banner_fail
  System::Call 'user32::GetSystemMetrics(i 0) i.r3'
  System::Call 'user32::GetSystemMetrics(i 1) i.r4'
  IntOp $3 $3 - 440
  IntOp $3 $3 / 2
  IntOp $4 $4 - 150
  IntOp $4 $4 / 2
  System::Call 'user32::MoveWindow(i $YarmiBanner, i r3, i r4, i 440, i 150, i 1)'
  ; STM_SETIMAGE = 0x172, IMAGE_BITMAP = 0. The control repaints this bitmap.
  System::Call 'user32::SendMessage(i $YarmiBanner, i 0x172, i 0, i $YarmiBitmap)'
  System::Call 'user32::ShowWindow(i $YarmiBanner, i 5)'
  System::Call 'user32::SetForegroundWindow(i $YarmiBanner)'
  Goto yarmi_banner_done
yarmi_banner_fail:
  System::Call 'gdi32::DeleteObject(i $YarmiBitmap)'
  StrCpy $YarmiBitmap 0
yarmi_banner_done:
FunctionEnd

Function YarmiHideBanner
  IntCmp $YarmiBanner 0 yarmi_hide_bmp
  System::Call 'user32::DestroyWindow(i $YarmiBanner)'
  StrCpy $YarmiBanner 0
yarmi_hide_bmp:
  IntCmp $YarmiBitmap 0 yarmi_hide_done
  System::Call 'gdi32::DeleteObject(i $YarmiBitmap)'
  StrCpy $YarmiBitmap 0
yarmi_hide_done:
FunctionEnd
