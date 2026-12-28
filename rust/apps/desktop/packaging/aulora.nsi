; The installer for Windows. windows.ps1 fills in the names below.
;
; A 1.x app starts it as `/P /UPDATE /R /ARGS <arguments>` and ends at the same moment.
; docs/rust-redesign/desktop-packages.md says what has to stay as it was. The values in the
; registry, the options and the shortcuts are those of the installer that Tauri made for
; 1.x, and what sets the app's ID on a shortcut is taken from there:
;   Copyright 2019-2024 Tauri Programme within The Commons Conservancy
;   SPDX-License-Identifier: Apache-2.0 OR MIT
;
;   /S       asks and shows nothing
;   /P       shows only how far it is
;   /UPDATE  leaves the shortcuts as somebody arranged them
;   /R       starts the app afterwards, with a link if one follows /ARGS
;   /NS      makes no shortcuts
;   /D=path  another folder. It has to be the last
Unicode true
ManifestDPIAware true
ManifestDPIAwareness PerMonitorV2
ManifestSupportedOS Win10
RequestExecutionLevel user
SetCompressor /SOLID lzma

!include MUI2.nsh
!include FileFunc.nsh
!include LogicLib.nsh
!include WinVer.nsh
!include x64.nsh
!include "Win\COM.nsh"
!include "Win\Propkey.nsh"
!include "Win\RestartManager.nsh"

!define NAME "Aulora"
!define MAKER "SPWND"
!define ID "dev.spwnd.aulora"
!define EXE "aulora-desktop.exe"
!define PLACE "Software\${MAKER}\${NAME}"
!define ENTRY "Software\Microsoft\Windows\CurrentVersion\Uninstall\${NAME}"
!define LINKS "Software\Classes\aulora"
; Windows 10 1809. 1.x needs WebView2, which older ones don't get any more either.
!define OLDEST 17763
; Only says that nobody has chosen a folder.
!define NOWHERE "nowhere\${NAME}"

Name "${NAME}"
BrandingText "Copyright 2026 Aulora"
OutFile "${TARGET}"
InstallDir "${NOWHERE}"
ShowInstDetails nevershow
ShowUninstDetails nevershow

VIProductVersion "${NUMBERS}"
VIAddVersionKey "ProductName" "${NAME}"
VIAddVersionKey "FileDescription" "${NAME}"
VIAddVersionKey "CompanyName" "${MAKER}"
VIAddVersionKey "LegalCopyright" "Copyright 2026 Aulora"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"

; Each is 1 or empty.
Var Passive
Var Updating
Var NoShortcuts
Var WithData
Var DataBox

!define MUI_ICON "${ICON}"
!define MUI_UNICON "${ICON}"
!define MUI_ABORTWARNING

!define MUI_PAGE_CUSTOMFUNCTION_PRE SkipPage
!insertmacro MUI_PAGE_WELCOME
!define MUI_PAGE_CUSTOMFUNCTION_PRE SkipPage
!insertmacro MUI_PAGE_LICENSE "${LEGAL}\LICENSE"
!define MUI_PAGE_CUSTOMFUNCTION_PRE SkipPage
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!define MUI_FINISHPAGE_RUN
!define MUI_FINISHPAGE_RUN_FUNCTION StartApp
!define MUI_FINISHPAGE_SHOWREADME
!define MUI_FINISHPAGE_SHOWREADME_TEXT "Create desktop shortcut"
!define MUI_FINISHPAGE_SHOWREADME_FUNCTION DesktopShortcut
!define MUI_PAGE_CUSTOMFUNCTION_PRE SkipPage
!insertmacro MUI_PAGE_FINISH

!define MUI_PAGE_CUSTOMFUNCTION_SHOW un.ShowDataBox
!define MUI_PAGE_CUSTOMFUNCTION_LEAVE un.ReadDataBox
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES

!insertmacro MUI_LANGUAGE "English"

; Notifications come from the app with this ID, and pins stay together by it.
!macro SetAppId shortcut
  !insertmacro ComHlpr_CreateInProcInstance ${CLSID_ShellLink} ${IID_IShellLink} r0 ""
  ${If} $0 P<> 0
    ${IUnknown::QueryInterface} $0 '("${IID_IPersistFile}",.r1)'
    ${If} $1 P<> 0
      ${IPersistFile::Load} $1 '("${shortcut}", ${STGM_READWRITE})'
      ${IUnknown::QueryInterface} $0 '("${IID_IPropertyStore}",.r2)'
      ${If} $2 P<> 0
        System::Call 'Oleaut32::SysAllocString(w "${ID}") i.r3'
        System::Call '*${SYSSTRUCT_PROPERTYKEY}(${PKEY_AppUserModel_ID})p.r4'
        System::Call '*${SYSSTRUCT_PROPVARIANT}(${VT_BSTR},,&i4 $3)p.r5'
        ${IPropertyStore::SetValue} $2 '($4,$5)'
        System::Call 'Oleaut32::SysFreeString($3)'
        System::Free $4
        System::Free $5
        ${IPropertyStore::Commit} $2 ""
        ${IUnknown::Release} $2 ""
        ${IPersistFile::Save} $1 '("${shortcut}",1)'
      ${EndIf}
      ${IUnknown::Release} $1 ""
    ${EndIf}
    ${IUnknown::Release} $0 ""
  ${EndIf}
!macroend

; Sets one of the variables above if the option is there.
!macro ReadOption option variable
  ClearErrors
  ${GetOptions} $CMDLINE "${option}" $0
  ${IfNot} ${Errors}
    StrCpy ${variable} 1
  ${EndIf}
!macroend

; Goes on once nobody uses the program any more. It changes nothing before that, so if this
; fails, the old app is still whole.
!macro CloseApp
  ${If} ${FileExists} "$INSTDIR\${EXE}"
    StrCpy $R8 0
    ${Do}
      ; Windows lets nobody write to a program that runs.
      ClearErrors
      FileOpen $0 "$INSTDIR\${EXE}" a
      ${IfNot} ${Errors}
        FileClose $0
        ${ExitDo}
      ${EndIf}
      ; An app that updates itself is just ending, so it gets five seconds. Somebody who
      ; started this by hand is asked at once.
      ${If} $R8 = 0
      ${AndIf} $Passive != 1
        MessageBox MB_OKCANCEL|MB_ICONEXCLAMATION "${NAME} is running. Press OK to close it and go on." /SD IDOK IDOK +2
          Abort "${NAME} is still running."
      ${EndIf}
      ${If} $R8 = 0
      ${AndIf} $Passive != 1
      ${OrIf} $R8 = 20
        !insertmacro RestartManager_ShutdownFile "$INSTDIR\${EXE}" $1
        DetailPrint "Closing ${NAME}: $1"
      ${EndIf}
      ${If} $R8 >= 120
        SetErrorLevel 2
        MessageBox MB_OK|MB_ICONSTOP "${NAME} is still running and could not be closed. Nothing was changed. Close it and try again." /SD IDOK
        Abort "${NAME} is still running."
      ${EndIf}
      IntOp $R8 $R8 + 1
      Sleep 250
    ${Loop}
  ${EndIf}
!macroend

Function .onInit
  SetShellVarContext current
  !insertmacro ReadOption "/P" $Passive
  !insertmacro ReadOption "/UPDATE" $Updating
  !insertmacro ReadOption "/NS" $NoShortcuts

  ${If} ${RunningX64}
    SetRegView 64
  ${EndIf}
  ${If} $INSTDIR == "${NOWHERE}"
    ; Where the app is already, also that of 1.x.
    ReadRegStr $INSTDIR HKCU "${PLACE}" ""
    ${If} $INSTDIR == ""
      StrCpy $INSTDIR "$LOCALAPPDATA\${NAME}"
    ${EndIf}
  ${EndIf}

  ; The updater of 1.x asks nobody whether this computer can run the new app. So the old one
  ; stays where it can't.
  StrCpy $0 ""
  ${IfNot} ${RunningX64}
    StrCpy $0 "a 64-bit Windows"
  ${ElseIfNot} ${AtLeastWin10}
  ${OrIfNot} ${AtLeastBuild} ${OLDEST}
    StrCpy $0 "Windows 10, version 1809 or newer"
  ${EndIf}
  ${If} $0 != ""
    MessageBox MB_OK|MB_ICONSTOP "This version of ${NAME} needs $0. Nothing was changed." /SD IDOK
    Call StartAgain
    SetErrorLevel 3
    Quit
  ${EndIf}
FunctionEnd

Function SkipPage
  ${If} $Passive = 1
    Abort
  ${EndIf}
FunctionEnd

Function StartApp
  SetOutPath $INSTDIR
  Exec '"$INSTDIR\${EXE}"'
FunctionEnd

; If /R asks for it.
Function StartAgain
  ClearErrors
  ${GetOptions} $CMDLINE "/R" $1
  ${IfNot} ${Errors}
  ${AndIf} ${FileExists} "$INSTDIR\${EXE}"
    ${GetOptions} $CMDLINE "/ARGS" $1
    ; With any other argument the app keeps nothing that somebody does in it.
    StrCpy $2 $1 9
    ${If} $2 == "aulora://"
      StrCpy $1 ' "$1"'
    ${Else}
      StrCpy $1 ""
    ${EndIf}
    SetOutPath $INSTDIR
    Exec '"$INSTDIR\${EXE}"$1'
  ${EndIf}
FunctionEnd

Function DesktopShortcut
  CreateShortcut "$DESKTOP\${NAME}.lnk" "$INSTDIR\${EXE}"
  !insertmacro SetAppId "$DESKTOP\${NAME}.lnk"
FunctionEnd

Section
  SetOutPath $INSTDIR
  !insertmacro CloseApp

  File "/oname=${EXE}" "${PROGRAM}"
  ; Those of 1.x are about other parts, and an update doesn't run its uninstaller. Only 1.x
  ; has a file of this name. Without it the folder could be somebody's own.
  ${If} ${FileExists} "$INSTDIR\legal\THIRD_PARTY_NOTICES.md"
    RMDir /r "$INSTDIR\legal"
  ${EndIf}
  SetOutPath "$INSTDIR\legal"
  File /r "${LEGAL}\*.*"
  SetOutPath $INSTDIR
  WriteUninstaller "$INSTDIR\uninstall.exe"

  WriteRegStr HKCU "${PLACE}" "" $INSTDIR
  WriteRegStr HKCU "${LINKS}" "" "URL:${ID} protocol"
  WriteRegStr HKCU "${LINKS}" "URL Protocol" ""
  WriteRegStr HKCU "${LINKS}\DefaultIcon" "" '"$INSTDIR\${EXE}",0'
  WriteRegStr HKCU "${LINKS}\shell\open\command" "" '"$INSTDIR\${EXE}" "%1"'

  ; One entry in the list of programs, because it is the same as that of 1.x.
  WriteRegStr HKCU "${ENTRY}" "MainBinaryName" "${EXE}"
  WriteRegStr HKCU "${ENTRY}" "DisplayName" "${NAME}"
  WriteRegStr HKCU "${ENTRY}" "DisplayIcon" '"$INSTDIR\${EXE}"'
  WriteRegStr HKCU "${ENTRY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${ENTRY}" "Publisher" "${MAKER}"
  WriteRegStr HKCU "${ENTRY}" "InstallLocation" '"$INSTDIR"'
  WriteRegStr HKCU "${ENTRY}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegDWORD HKCU "${ENTRY}" "NoModify" 1
  WriteRegDWORD HKCU "${ENTRY}" "NoRepair" 1
  ${GetSize} "$INSTDIR" "/S=0K" $0 $1 $2
  WriteRegDWORD HKCU "${ENTRY}" "EstimatedSize" $0

  ${If} $Updating != 1
  ${AndIf} $NoShortcuts != 1
    CreateShortcut "$SMPROGRAMS\${NAME}.lnk" "$INSTDIR\${EXE}"
    !insertmacro SetAppId "$SMPROGRAMS\${NAME}.lnk"
    ; Otherwise the last page asks.
    ${If} $Passive = 1
    ${OrIf} ${Silent}
      Call DesktopShortcut
    ${EndIf}
  ${EndIf}

  ; The system looks at the icons and links anew.
  System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0x1000, p 0, p 0)'
  ${If} $Passive = 1
    SetAutoClose true
  ${EndIf}
SectionEnd

Function .onInstSuccess
  ${If} $Passive = 1
  ${OrIf} ${Silent}
    Call StartAgain
  ${EndIf}
FunctionEnd

Function un.onInit
  SetShellVarContext current
  ${If} ${RunningX64}
    SetRegView 64
  ${EndIf}
FunctionEnd

Function un.ShowDataBox
  FindWindow $1 "#32770" "" $HWNDPARENT
  ; In the units of a dialog, which follow the size of its letters.
  System::Call '*(i 0, i 70, i 300, i 80)p.r2'
  System::Call 'user32::MapDialogRect(p r1, p r2)'
  System::Call '*$2(i.r3, i.r4, i.r5, i.r6)'
  System::Free $2
  IntOp $6 $6 - $4
  System::Call 'user32::CreateWindowEx(i 0, w "BUTTON", w "Delete the application data", i ${WS_CHILD}|${WS_VISIBLE}|${WS_TABSTOP}|${BS_AUTOCHECKBOX}, i r3, i r4, i r5, i r6, p r1, p 0, p 0, p 0)p.r7'
  StrCpy $DataBox $7
  SendMessage $HWNDPARENT ${WM_GETFONT} 0 0 $1
  SendMessage $DataBox ${WM_SETFONT} $1 1
FunctionEnd

Function un.ReadDataBox
  SendMessage $DataBox ${BM_GETCHECK} 0 0 $WithData
FunctionEnd

Section Uninstall
  !insertmacro CloseApp

  Delete "$INSTDIR\${EXE}"
  Delete "$INSTDIR\legal\LICENSE"
  Delete "$INSTDIR\legal\NOTICE"
  Delete "$INSTDIR\legal\COMMERCIAL.md"
  Delete "$INSTDIR\legal\THIRD_PARTY_NOTICES.txt"
  RMDir "$INSTDIR\legal"
  Delete "$INSTDIR\uninstall.exe"
  ; Only if nothing else is in it.
  SetOutPath $TEMP
  RMDir "$INSTDIR"

  ; Unless another copy of the app has them now.
  ReadRegStr $0 HKCU "${LINKS}\shell\open\command" ""
  ${If} $0 == '"$INSTDIR\${EXE}" "%1"'
    DeleteRegKey HKCU "${LINKS}"
  ${EndIf}
  DeleteRegKey HKCU "${ENTRY}"
  Delete "$SMPROGRAMS\${NAME}.lnk"
  Delete "$DESKTOP\${NAME}.lnk"

  ${If} $WithData = 1
    DeleteRegKey HKCU "${PLACE}"
    DeleteRegKey /ifempty HKCU "Software\${MAKER}"
    RMDir /r "$APPDATA\${ID}"
    RMDir /r "$LOCALAPPDATA\${ID}"
  ${EndIf}
SectionEnd
