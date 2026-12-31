; Installer hooks for the NSIS setup (Tauri calls these for a normal install and for /S).
; This test build installs next to YarmiplayServerTV. It must not uninstall that
; product, stop its process, or delete %APPDATA%\Yarmiplay or %LOCALAPPDATA%\Yarmiplay.

Var YarmiBanner
Var YarmiBitmap

!macro NSIS_HOOK_PREINSTALL
  StrCpy $YarmiBanner 0
  StrCpy $YarmiBitmap 0
  ; Silent installs (the updater passes /S) have no wizard page. Show a small window instead.
  IfSilent 0 yarmi_after_banner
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

; Lilac window: background #101426, text #F5F0FC, bar #B98BE6.
; Drawn into a bitmap. A one-shot DrawText on the window itself is erased on the next paint.
Function YarmiShowBanner
  System::Call 'user32::GetDC(i 0) i.r6'
  IntCmp $6 0 yarmi_banner_done
  System::Call 'gdi32::CreateCompatibleDC(i r6) i.r7'
  System::Call 'gdi32::CreateCompatibleBitmap(i r6, i 440, i 150) i.s'
  Pop $YarmiBitmap
  System::Call 'gdi32::SelectObject(i r7, i $YarmiBitmap) i.r9'
  System::Call 'user32::ReleaseDC(i 0, i r6)'
  ; COLORREF is 0x00BBGGRR. #101426 -> 0x00261410, #F5F0FC -> 0x00FCF0F5, #B98BE6 -> 0x00E68BB9.
  System::Call '*(i 0, i 0, i 440, i 150) p.r5'
  System::Call 'gdi32::CreateSolidBrush(i 0x00261410) i.r3'
  System::Call 'user32::FillRect(i r7, p r5, i r3)'
  System::Call 'gdi32::DeleteObject(i r3)'
  System::Call 'gdi32::SetBkMode(i r7, i 1)'
  System::Call 'gdi32::SetTextColor(i r7, i 0x00FCF0F5)'
  System::Call 'user32::DrawText(i r7, t "Installing Comfyplay Server...", i -1, p r5, i 0x25)'
  System::Call 'gdi32::CreateSolidBrush(i 0x00E68BB9) i.r3'
  System::Call '*(i 24, i 118, i 416, i 126) p.r4'
  System::Call 'user32::FillRect(i r7, p r4, i r3)'
  System::Call 'gdi32::DeleteObject(i r3)'
  System::Call 'gdi32::SelectObject(i r7, i r9)'
  System::Call 'gdi32::DeleteDC(i r7)'
  System::Free $r5
  System::Free $r4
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
