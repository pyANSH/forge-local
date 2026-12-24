; Forge keeps small helper processes; they would hold the old files open.
!macro StopForge
  nsExec::Exec 'taskkill /F /IM forge.exe'
!macroend

; Reads and writes the raw text, so entries such as %USERPROFILE%\bin stay as they are. The folder goes along as a
; variable: a name in it such as O'Neil would end a text in the command.
!macro ChangePath NEW
  System::Call 'Kernel32::SetEnvironmentVariable(t "FORGE_DIR", t "$INSTDIR")'
  nsExec::Exec `powershell -NoProfile -Command "$$k=[Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Environment',$$true); $$old=@(([string]$$k.GetValue('Path','','DoNotExpandEnvironmentNames')) -split ';' | Where-Object { $$_ -and $$_ -ne $$env:FORGE_DIR }); $$k.SetValue('Path', ((${NEW}) -join ';'), 'ExpandString')"`
  SendMessage ${HWND_BROADCAST} ${WM_SETTINGCHANGE} 0 "STR:Environment" /TIMEOUT=3000
!macroend

; Installing.
Section
  !insertmacro StopForge
  ; "forge" in every terminal of this user, unless a person took it off the PATH in Forge's settings (command.rs): an
  ; update must not put it back.
  ReadRegStr $0 HKCU "Software\Forge" "Path"
  ClearErrors
  ${If} $0 != "off"
    !insertmacro ChangePath "$$old + $$env:FORGE_DIR"
  ${EndIf}
  ; Forge waits beside the clock from the start of the computer, so paired devices reach it. Someone who switched that
  ; off in Task Manager keeps it off: Windows remembers that in another place.
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "Forge" '"$INSTDIR\forge-app.exe" --hidden'
SectionEnd

; Uninstalling, before the files go.
Section "un.Forge"
  !insertmacro StopForge
  ; What a person chose about the PATH stays: an update can begin with this.
  !insertmacro ChangePath "$$old"
  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "Forge"
SectionEnd
