; Forge keeps small helper processes; they would hold the old files open.
!macro StopForge
  nsExec::Exec 'taskkill /F /IM forge.exe'
!macroend

; Reads and writes the raw text, so entries such as %USERPROFILE%\bin stay as they are.
!macro ChangePath NEW
  nsExec::Exec `powershell -NoProfile -Command "$$k=[Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Environment',$$true); $$old=@(([string]$$k.GetValue('Path','','DoNotExpandEnvironmentNames')) -split ';' | Where-Object { $$_ -and $$_ -ne '$INSTDIR' }); $$k.SetValue('Path', ((${NEW}) -join ';'), 'ExpandString')"`
  SendMessage ${HWND_BROADCAST} ${WM_SETTINGCHANGE} 0 "STR:Environment" /TIMEOUT=3000
!macroend

; Installing.
Section
  !insertmacro StopForge
  ; "forge" in every terminal of this user.
  !insertmacro ChangePath "$$old + '$INSTDIR'"
  ; Forge waits beside the clock from the start of the computer, so paired devices reach it. Someone who switched that
  ; off in Task Manager keeps it off: Windows remembers that in another place.
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "Forge" '"$INSTDIR\forge-app.exe" --hidden'
SectionEnd

; Uninstalling, before the files go.
Section "un.Forge"
  !insertmacro StopForge
  !insertmacro ChangePath "$$old"
  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "Forge"
SectionEnd
