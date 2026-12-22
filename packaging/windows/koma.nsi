; Koma-1's installer for Windows, for people who have never set up a server:
; one file to run, one question that matters (where the library goes), and
; the browser opens on the page that makes their account.
;
;   packaging/windows/build.sh <folder for it>
;
; Silently, for tests and for many computers:
;   Koma-1-1.0.0-setup.exe /S [/DATA=D:\Koma-1] [/ONLYHERE]
; Started by Koma-1's icon to update it, already agreed to: it begins at once.
;   Koma-1-1.1.0-setup.exe /UPDATE
;
; What it makes: the program in Program Files, a service named Koma-1 with an
; account of its own (NT SERVICE\Koma-1) that may write in the data folder and
; nowhere else, an icon by the clock, and a Start menu entry. Installed over
; an older one it replaces the program and asks nothing; if the new one does
; not start, the old one is put back.

Unicode true
SetCompressor /SOLID lzma
!include MUI2.nsh
!include LogicLib.nsh
!include FileFunc.nsh
!include WinVer.nsh
!include x64.nsh
!include nsDialogs.nsh

!define SERVICE "Koma-1"
!define SETTINGS "Software\Koma-1"
!define UNINSTALL "Software\Microsoft\Windows\CurrentVersion\Uninstall\Koma-1"
!define RUN "Software\Microsoft\Windows\CurrentVersion\Run"
; Administrators, Windows itself, everyone who uses the computer.
!define ADMINS "*S-1-5-32-544"
!define SYSTEM "*S-1-5-18"
!define USERS "*S-1-5-32-545"

Name "Koma-1"
OutFile "${OUT}"
InstallDir "$PROGRAMFILES64\Koma-1"
RequestExecutionLevel admin
ManifestDPIAware true
BrandingText "Koma-1 ${VERSION}"
VIProductVersion "${NUMBER}.0"
VIAddVersionKey ProductName "Koma-1"
VIAddVersionKey CompanyName "Koma-1"
VIAddVersionKey FileDescription "Koma-1 installer"
VIAddVersionKey ProductVersion "${VERSION}"
VIAddVersionKey FileVersion "${VERSION}"
VIAddVersionKey LegalCopyright "Koma-1 contributors"

Var Data      ; the folder for the library
Var Port
Var Upgrade   ; 1: over an installed one
Var Updating  ; 1: that, asked for by the icon
Var OldServer ; while it is replaced: where the old koma.exe is
Var OldIcon   ; and the old Koma-1.exe
Var OnlyHere  ; 1: this computer only, no way through the firewall
Var Elsewhere ; the last page: the address for other devices
Var Check
Var Keep      ; uninstalling: 0 to delete the library too

!define MUI_ICON "..\..\crates\koma\assets\brand\koma.ico"
!define MUI_UNICON "..\..\crates\koma\assets\brand\koma.ico"
!define MUI_ABORTWARNING

!define MUI_PAGE_CUSTOMFUNCTION_PRE SkipIfUpdating
!define MUI_WELCOMEPAGE_TITLE "$(WelcomeTitle)"
!define MUI_WELCOMEPAGE_TEXT "$(WelcomeText)"
!insertmacro MUI_PAGE_WELCOME

!define MUI_PAGE_CUSTOMFUNCTION_PRE SkipIfUpgrade
!define MUI_PAGE_CUSTOMFUNCTION_LEAVE CheckData
!define MUI_PAGE_HEADER_TEXT "Where should your library go?"
!define MUI_PAGE_HEADER_SUBTEXT "Koma-1 keeps its own copy of every book you add."
!define MUI_DIRECTORYPAGE_TEXT_TOP "Pick a drive with room for all your books. Koma-1 needs a folder of its own, so choose an empty folder or a new one. It cannot be changed later from inside Koma-1.$\r$\n$\r$\nThe files you already have stay where they are."
!define MUI_DIRECTORYPAGE_TEXT_DESTINATION "Library folder"
!define MUI_DIRECTORYPAGE_VARIABLE $Data
!insertmacro MUI_PAGE_DIRECTORY

Page custom DevicesPage DevicesLeave
!insertmacro MUI_PAGE_INSTFILES

!define MUI_FINISHPAGE_TITLE "Koma-1 is ready"
!define MUI_FINISHPAGE_TEXT "$(FinishText)"
!define MUI_FINISHPAGE_RUN
!define MUI_FINISHPAGE_RUN_TEXT "Open Koma-1 in my browser"
!define MUI_FINISHPAGE_RUN_FUNCTION OpenKoma
!insertmacro MUI_PAGE_FINISH

!insertmacro MUI_UNPAGE_CONFIRM
UninstPage custom un.LibraryPage un.LibraryLeave
!insertmacro MUI_UNPAGE_INSTFILES

!insertmacro MUI_LANGUAGE "English"

LangString WelcomeTitle ${LANG_ENGLISH} "Welcome to Koma-1"
LangString WelcomeText ${LANG_ENGLISH} "Koma-1 keeps your manga, comics and books on this computer, and lets you read them in a browser: here, on your phone, or on a tablet.$\r$\n$\r$\nThis takes about a minute. You choose a folder for your library, and then make your account.$\r$\n$\r$\nClick Next to go on."
LangString FinishText ${LANG_ENGLISH} "Koma-1 runs in the background and starts with the computer. Its icon by the clock opens it, stops it and starts it.$Elsewhere"

; Runs a program; stops the installation with what it said if it fails.
!macro Must WHAT COMMAND
  DetailPrint "${WHAT}"
  nsExec::ExecToStack `${COMMAND}`
  Pop $0
  Pop $1
  ${If} $0 != 0
    DetailPrint `${COMMAND}`
    DetailPrint "$0: $1"
    SetErrorLevel 2
    MessageBox MB_OK|MB_ICONSTOP "Koma-1 could not be installed: this step failed.$\r$\n$\r$\n${WHAT}$\r$\n$1" /SD IDOK
    Abort
  ${EndIf}
!macroend
!define Must "!insertmacro Must"

; Runs a program, whatever comes of it.
!macro Try COMMAND
  nsExec::ExecToStack `${COMMAND}`
  Pop $0
  Pop $1
!macroend
!define Try "!insertmacro Try"

Function .onInit
  ${IfNot} ${RunningX64}
  ${OrIfNot} ${AtLeastWin10}
    MessageBox MB_OK|MB_ICONSTOP "Koma-1 needs 64-bit Windows 10 or newer." /SD IDOK
    SetErrorLevel 2
    Quit
  ${EndIf}
  SetRegView 64
  SetShellVarContext all

  StrCpy $Upgrade 0
  ReadRegStr $0 HKLM "${UNINSTALL}" "UninstallString"
  ReadRegStr $Data HKLM "${SETTINGS}" "Data"
  ReadRegStr $Port HKLM "${SETTINGS}" "Port"
  ${If} $0 != ""
  ${AndIf} $Data != ""
    StrCpy $Upgrade 1
  ${EndIf}
  ${GetParameters} $0
  StrCpy $Updating 0
  ClearErrors
  ${GetOptions} $0 "/UPDATE" $1
  ${IfNot} ${Errors}
    StrCpy $Updating $Upgrade
  ${EndIf}
  ${If} $Upgrade = 0
    ClearErrors
    ${GetOptions} $0 "/DATA=" $1
    ${IfNot} ${Errors}
      StrCpy $Data $1
    ${EndIf}
    ${If} $Data == ""
      StrCpy $Data "$APPDATA\Koma-1" ; for all users: C:\ProgramData
    ${EndIf}
  ${EndIf}
  StrCpy $OnlyHere 0
  ClearErrors
  ${GetOptions} $0 "/ONLYHERE" $1
  ${IfNot} ${Errors}
    StrCpy $OnlyHere 1
  ${EndIf}
FunctionEnd

Function SkipIfUpdating
  ${If} $Updating = 1
    Abort
  ${EndIf}
FunctionEnd

Function SkipIfUpgrade
  ${If} $Upgrade = 1
    Abort
  ${EndIf}
FunctionEnd

Function CheckData
  ; A \ at its end would run into the quote after it.
  StrCpy $0 $Data 1 -1
  ${If} $0 == "\"
    StrCpy $Data $Data -1
  ${EndIf}
  ; Unpacked only now that a folder is chosen: an installer that puts a program
  ; in the temporary folder as soon as it opens is what virus scanners distrust.
  InitPluginsDir
  File "/oname=$PLUGINSDIR\koma.exe" "${BIN}/koma.exe"
  nsExec::ExecToStack '"$PLUGINSDIR\koma.exe" check-folder "$Data"'
  Pop $0
  Pop $1
  ${If} $0 != 0
    ${If} ${Silent}
      SetErrorLevel 3
      Quit
    ${EndIf}
    MessageBox MB_OK|MB_ICONEXCLAMATION "$1"
    Abort
  ${EndIf}
FunctionEnd

Function DevicesPage
  Call SkipIfUpgrade
  !insertmacro MUI_HEADER_TEXT "Read on your other devices?" "Your phone or tablet can open Koma-1 too."
  nsDialogs::Create 1018
  Pop $0
  ${NSD_CreateCheckbox} 0 0 100% 12u "Let other devices on my home network open Koma-1"
  Pop $Check
  ${If} $OnlyHere = 0
    ${NSD_Check} $Check
  ${EndIf}
  ${NSD_CreateLabel} 12u 18u 95% 40u "They need to be on the same Wi-Fi or network as this computer, and each person signs in with their own account. Nothing is opened to the internet."
  Pop $0
  nsDialogs::Show
FunctionEnd

Function DevicesLeave
  ${NSD_GetState} $Check $0
  ${If} $0 = ${BST_CHECKED}
    StrCpy $OnlyHere 0
  ${Else}
    StrCpy $OnlyHere 1
  ${EndIf}
FunctionEnd

; As the person at the computer, not as the administrator we run as: Explorer
; is theirs, and starts it for us.
Function OpenKoma
  Exec '"$WINDIR\explorer.exe" "$INSTDIR\Koma-1.exe"'
FunctionEnd

; Closes the icon and stops the service, so that their files can be replaced.
!macro StopKoma
  FindWindow $0 "Koma-1 icon"
  ${If} $0 <> 0
    SendMessage $0 16 0 0 /TIMEOUT=5000 ; WM_CLOSE
  ${EndIf}
  DetailPrint "Stopping Koma-1"
  ${Try} '"$SYSDIR\net.exe" stop "${SERVICE}"'
  Sleep 1000
!macroend

; Renames a file, if it is there; tries for five seconds, as a virus scanner
; may have it open. $R4 is 1 once a file could not be renamed, and then no
; other is.
!macro Move FROM TO
  ${If} $R4 = 0
  ${AndIf} ${FileExists} "${FROM}"
    StrCpy $R4 1
    ${ForEach} $R1 1 10 + 1
      ClearErrors
      Rename "${FROM}" "${TO}"
      ${IfNot} ${Errors}
        StrCpy $R4 0
        ${Break}
      ${EndIf}
      Sleep 500
    ${Next}
  ${EndIf}
!macroend
!define Move "!insertmacro Move"

; An update that did not work: says so, once Koma-1 runs as before.
!macro NotUpdated WHY
  DetailPrint "${WHY}"
  SetErrorLevel 2
  MessageBox MB_OK|MB_ICONEXCLAMATION "Koma-1 was not updated. The version you had is still installed.$\r$\n$\r$\n${WHY}" /SD IDOK
  Abort
!macroend
!define NotUpdated "!insertmacro NotUpdated"

; Puts the old program back in its place and starts it.
Function PutBack
  DetailPrint "Putting the version you had back"
  !insertmacro StopKoma
  StrCpy $R4 0
  ${If} ${FileExists} "$OldServer"
    Delete "$INSTDIR\koma.exe"
    ${Move} "$OldServer" "$INSTDIR\koma.exe"
  ${EndIf}
  ${If} ${FileExists} "$OldIcon"
    Delete "$INSTDIR\Koma-1.exe"
    ${Move} "$OldIcon" "$INSTDIR\Koma-1.exe"
  ${EndIf}
  Delete "$INSTDIR\koma.new"
  Delete "$INSTDIR\Koma-1.new"
  ${Try} '"$SYSDIR\net.exe" start "${SERVICE}"'
FunctionEnd

; Over an installed one. The new files are unpacked beside the old while it
; still runs; then it is stopped, they change places, and the new one has to
; answer. Until it does, the old files are kept.
Function Replace
  Delete "$INSTDIR\koma.new"
  Delete "$INSTDIR\Koma-1.new"
  Delete "$INSTDIR\*.tmp"
  SetOverwrite try
  ClearErrors
  File "/oname=koma.new" "${BIN}/koma.exe"
  File "/oname=Koma-1.new" "${BIN}/Koma-1.exe"
  ${If} ${Errors}
    Delete "$INSTDIR\koma.new"
    Delete "$INSTDIR\Koma-1.new"
    ${NotUpdated} "Its files could not be written: the drive may be full."
  ${EndIf}
  SetOverwrite on
  ; Names nothing has yet: an icon still open for someone else keeps its file.
  GetTempFileName $OldServer "$INSTDIR"
  Delete "$OldServer"
  GetTempFileName $OldIcon "$INSTDIR"
  Delete "$OldIcon"

  !insertmacro StopKoma
  StrCpy $R4 0
  ${Move} "$INSTDIR\koma.exe" "$OldServer"
  ${Move} "$INSTDIR\Koma-1.exe" "$OldIcon"
  ${Move} "$INSTDIR\koma.new" "$INSTDIR\koma.exe"
  ${Move} "$INSTDIR\Koma-1.new" "$INSTDIR\Koma-1.exe"
  ${If} $R4 = 1
    Call PutBack
    ${NotUpdated} "Another program is using its files. Close it, or restart the computer, and try again."
  ${EndIf}

  DetailPrint "Starting Koma-1"
  ${Try} '"$SYSDIR\net.exe" start "${SERVICE}"'
  ${If} $0 = 0
    ${ForEach} $R1 1 30 + 1
      Sleep 1000
      ${Try} '"$INSTDIR\koma.exe" healthcheck --listen 127.0.0.1:$Port'
      ${If} $0 = 0
        ${Break}
      ${EndIf}
    ${Next}
  ${EndIf}
  ${If} $0 != 0
    ; A large library takes longer to upgrade: it runs, and says so on its
    ; pages. sc fails for a service that does not run.
    ${Try} '"$SYSDIR\sc.exe" interrogate "${SERVICE}"'
    ${If} $0 != 0
      Call PutBack
      ${NotUpdated} "The new version did not start. The log in your library folder says why: $Data\logs\koma.log"
    ${EndIf}
  ${EndIf}
  Delete /REBOOTOK "$OldServer"
  Delete /REBOOTOK "$OldIcon"
  SetRebootFlag false
FunctionEnd

Section "Koma-1"
  ${If} $Upgrade = 0
    ${If} ${Silent}
      Call CheckData
    ${EndIf}
  ${EndIf}
  SetOutPath "$INSTDIR"
  ${If} $Upgrade = 1
    Call Replace
  ${Else}
    !insertmacro StopKoma
    File "${BIN}/koma.exe"
    File "${BIN}/Koma-1.exe"
  ${EndIf}
  File /r "${BIN}/licences"
  WriteUninstaller "$INSTDIR\uninstall.exe"

  ${If} $Upgrade = 0
    nsExec::ExecToStack '"$INSTDIR\koma.exe" free-port'
    Pop $0
    Pop $Port
    ${If} $0 != 0
      StrCpy $Port 9001
    ${EndIf}

    CreateDirectory "$Data"
    ; Left by one that was installed before.
    ${Try} '"$SYSDIR\sc.exe" delete "${SERVICE}"'
    StrCpy $2 "127.0.0.1"
    ${If} $OnlyHere = 0
      StrCpy $2 "0.0.0.0"
    ${EndIf}
    ${Must} "Setting up the service" '"$SYSDIR\sc.exe" create "${SERVICE}" start= auto obj= "NT SERVICE\${SERVICE}" DisplayName= "Koma-1" binPath= "\"$INSTDIR\koma.exe\" service --listen $2:$Port --data \"$Data\""'
    ${Try} '"$SYSDIR\sc.exe" description "${SERVICE}" "Your library of manga, comics and books, at http://localhost:$Port"'
    ; Started again if it fails.
    ${Try} '"$SYSDIR\sc.exe" failure "${SERVICE}" reset= 86400 actions= restart/5000/restart/30000/restart/60000'
    ${Try} '"$SYSDIR\sc.exe" failureflag "${SERVICE}" 1'
    ; As Windows sets it, and whoever is at the computer (IU) may start (RP)
    ; and stop (WP) it: the icon does.
    ${Must} "Letting its icon start and stop it" '"$SYSDIR\sc.exe" sdset "${SERVICE}" D:(A;;CCLCSWRPWPDTLOCRRC;;;SY)(A;;CCDCLCSWRPWPDTLOCRSDRCWDWO;;;BA)(A;;CCLCSWRPWPLOCRRC;;;IU)(A;;CCLCSWLOCRRC;;;SU)'

    ; The databases hold passwords (hashed) and the key sessions are signed
    ; with: for the service and administrators only. But for the log, and
    ; what the icon needs to open the first page.
    ${Must} "Giving Koma-1 its folder" '"$SYSDIR\icacls.exe" "$Data" /inheritance:r /grant:r "${SYSTEM}:(OI)(CI)F" "${ADMINS}:(OI)(CI)F" "NT SERVICE\${SERVICE}:(OI)(CI)F" /Q'
    CreateDirectory "$Data\start"
    CreateDirectory "$Data\logs"
    ${Must} "Giving Koma-1 its folder" '"$SYSDIR\icacls.exe" "$Data\start" /grant "${USERS}:(OI)(CI)RX" /Q'
    ${Must} "Giving Koma-1 its folder" '"$SYSDIR\icacls.exe" "$Data\logs" /grant "${USERS}:(OI)(CI)RX" /Q'

    ${Try} '"$SYSDIR\netsh.exe" advfirewall firewall delete rule name="Koma-1"'
    ${If} $OnlyHere = 0
      ; Whatever kind of network Windows takes it for, but only from within it.
      ${Must} "Letting your other devices in" '"$SYSDIR\netsh.exe" advfirewall firewall add rule name="Koma-1" dir=in action=allow protocol=TCP localport=$Port remoteip=localsubnet program="$INSTDIR\koma.exe"'
    ${EndIf}
    WriteRegStr HKLM "${SETTINGS}" "Data" "$Data"
    WriteRegStr HKLM "${SETTINGS}" "Port" "$Port"
  ${EndIf}

  CreateShortcut "$SMPROGRAMS\Koma-1.lnk" "$INSTDIR\Koma-1.exe"
  WriteRegStr HKLM "${RUN}" "Koma-1" '"$INSTDIR\Koma-1.exe" --icon'
  WriteRegStr HKLM "${UNINSTALL}" "DisplayName" "Koma-1"
  WriteRegStr HKLM "${UNINSTALL}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKLM "${UNINSTALL}" "DisplayIcon" "$INSTDIR\Koma-1.exe"
  WriteRegStr HKLM "${UNINSTALL}" "Publisher" "Koma-1"
  WriteRegStr HKLM "${UNINSTALL}" "URLInfoAbout" "https://nukvah.github.io/koma1/"
  WriteRegStr HKLM "${UNINSTALL}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegStr HKLM "${UNINSTALL}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
  WriteRegDWORD HKLM "${UNINSTALL}" "NoModify" 1
  WriteRegDWORD HKLM "${UNINSTALL}" "NoRepair" 1
  ${GetSize} "$INSTDIR" "/S=0K" $0 $1 $2
  WriteRegDWORD HKLM "${UNINSTALL}" "EstimatedSize" $0

  ${If} $Upgrade = 0
    ${Must} "Starting Koma-1" '"$SYSDIR\net.exe" start "${SERVICE}"'
  ${EndIf}

  ${If} $Upgrade = 0
  ${AndIf} $OnlyHere = 0
    nsExec::ExecToStack '"$INSTDIR\koma.exe" address'
    Pop $0
    Pop $1
    ${If} $0 = 0
      StrCpy $Elsewhere "$\r$\n$\r$\nTo read on your phone or tablet, open its browser and go to:$\r$\n$\r$\nhttp://$1:$Port"
    ${EndIf}
  ${EndIf}
SectionEnd

Function un.onInit
  SetRegView 64
  SetShellVarContext all
  ReadRegStr $Data HKLM "${SETTINGS}" "Data"
  StrCpy $Keep 1
  ${GetParameters} $0
  ClearErrors
  ${GetOptions} $0 "/DELETELIBRARY" $1
  ${IfNot} ${Errors}
    StrCpy $Keep 0
  ${EndIf}
FunctionEnd

Function un.LibraryPage
  !insertmacro MUI_HEADER_TEXT "Keep or delete your library?" "Choose what happens to your books, accounts and reading progress."
  nsDialogs::Create 1018
  Pop $0
  ${NSD_CreateLabel} 0 0 100% 24u "Your library is in this folder:$\r$\n$Data"
  Pop $0
  ${NSD_CreateFirstRadioButton} 0 32u 100% 12u "&Keep my library"
  Pop $1
  ${NSD_CreateLabel} 12u 45u -12u 12u "Install Koma-1 again later and it is all still there."
  Pop $0
  ${NSD_CreateAdditionalRadioButton} 0 65u 100% 12u "&Delete my library and all its files"
  Pop $Check
  ${NSD_CreateLabel} 12u 78u -12u 36u "Warning: every book in this folder is deleted for good, with all accounts and reading progress. They do not go to the Recycle Bin. Copy what you want to keep somewhere else first."
  Pop $0
  SetCtlColors $0 "B00020" transparent
  ; Back from the next page, the choice is as it was left.
  ${If} $Keep = 0
    ${NSD_Check} $Check
  ${Else}
    ${NSD_Check} $1
  ${EndIf}
  nsDialogs::Show
FunctionEnd

Function un.LibraryLeave
  StrCpy $Keep 1
  ${NSD_GetState} $Check $0
  ${If} $0 = ${BST_CHECKED}
    MessageBox MB_YESNO|MB_ICONEXCLAMATION|MB_DEFBUTTON2 "Delete this folder and everything in it?$\r$\n$\r$\n$Data$\r$\n$\r$\nEvery book you added to Koma-1, the accounts and the reading progress are gone for good. This cannot be undone." IDYES delete
    Abort
    delete:
    StrCpy $Keep 0
  ${EndIf}
FunctionEnd

Section "Uninstall"
  !insertmacro StopKoma
  ${Try} '"$SYSDIR\sc.exe" delete "${SERVICE}"'
  ${Try} '"$SYSDIR\netsh.exe" advfirewall firewall delete rule name="Koma-1"'
  Delete "$SMPROGRAMS\Koma-1.lnk"
  DeleteRegValue HKLM "${RUN}" "Koma-1"
  DeleteRegKey HKLM "${UNINSTALL}"
  RMDir /r "$INSTDIR\licences"
  Delete "$INSTDIR\koma.exe"
  Delete "$INSTDIR\Koma-1.exe"
  Delete "$INSTDIR\uninstall.exe"
  ; Left by an update.
  Delete "$INSTDIR\*.tmp"
  RMDir "$INSTDIR"
  ; Kept, the folder is offered again by the next installation.
  ${If} $Keep = 0
    ${If} $Data != ""
    ${AndIf} ${FileExists} "$Data\accounts.db"
      ClearErrors
      RMDir /r "$Data"
      ${If} ${Errors}
        MessageBox MB_OK|MB_ICONEXCLAMATION "Some files could not be deleted: another program may be using them. You can delete this folder yourself:$\r$\n$\r$\n$Data" /SD IDOK
      ${EndIf}
    ${EndIf}
    DeleteRegKey HKLM "${SETTINGS}"
  ${EndIf}
SectionEnd
