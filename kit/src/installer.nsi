; Filled in by `cargo kit pack`. Installs for the current user, so it needs no administrator rights.

Unicode true
!include MUI2.nsh
!include LogicLib.nsh

!define NAME "@NAME@"
!define VERSION "@VERSION@"
!define UNINSTALL "Software\Microsoft\Windows\CurrentVersion\Uninstall\${NAME}"
!define RUN "Software\Microsoft\Windows\CurrentVersion\Run"

Name "${NAME}"
OutFile "@OUT@"
RequestExecutionLevel user
InstallDir "$LOCALAPPDATA\Programs\${NAME}"
InstallDirRegKey HKCU "${UNINSTALL}" "InstallLocation"
SetCompressor /SOLID lzma
BrandingText "${NAME} ${VERSION}"
ShowInstDetails nevershow
ShowUninstDetails nevershow

VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "${NAME}"
VIAddVersionKey "FileDescription" "${NAME} Setup"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "LegalCopyright" ""

!define MUI_ICON "@ICON@"
!define MUI_UNICON "@ICON@"
!define MUI_COMPONENTSPAGE_NODESC
!define MUI_PAGE_HEADER_TEXT "Install ${NAME}"
!define MUI_PAGE_HEADER_SUBTEXT "Version ${VERSION}"
!define MUI_COMPONENTSPAGE_TEXT_TOP "@ABOUT@. It closes for a moment if it is running. Your settings are kept."
!define MUI_COMPONENTSPAGE_TEXT_COMPLIST "Choose the extras you want:"
!define MUI_FINISHPAGE_RUN "$INSTDIR\${NAME}.exe"
!define MUI_FINISHPAGE_RUN_TEXT "Start ${NAME}"
!define MUI_FINISHPAGE_TEXT "${NAME} runs as an icon next to the clock. Click it to open the window."
!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

; Asks a window to close, and waits up to 10 seconds for it.
!macro CloseWindow CLASS TITLE
  StrCpy $1 0
  ${Do}
    FindWindow $0 "${CLASS}" "${TITLE}"
    ${If} $0 = 0
    ${OrIf} $1 >= 50
      ${Break}
    ${EndIf}
    System::Call "user32::PostMessageW(p $0, i 0x10, p 0, p 0)"
    Sleep 200
    IntOp $1 $1 + 1
  ${Loop}
!macroend

!macro CloseApp
  !insertmacro CloseWindow "Window Class" "${NAME}"
  !insertmacro CloseWindow "SecondGpu.${NAME}" ""
@OLD@
  ; A program can go on for a while after its window closed. Windows allows writing to it once it has ended.
  StrCpy $1 0
  ${DoWhile} ${FileExists} "$INSTDIR\${NAME}.exe"
    ClearErrors
    FileOpen $0 "$INSTDIR\${NAME}.exe" a
    ${IfNot} ${Errors}
      FileClose $0
      ${Break}
    ${EndIf}
    ${If} $1 = 50
      nsExec::Exec 'taskkill /F /IM "${NAME}.exe"'
      Pop $2
      Sleep 1000
      ${Break}
    ${EndIf}
    Sleep 200
    IntOp $1 $1 + 1
  ${Loop}
  ClearErrors
!macroend

; The app under an earlier name. Its own uninstaller keeps the settings and data.
!macro RemoveOld OLDNAME
  !insertmacro CloseWindow "Window Class" "${OLDNAME}"
  !insertmacro CloseWindow "SecondGpu.${OLDNAME}" ""
  ReadRegStr $3 HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\${OLDNAME}" "InstallLocation"
  ${If} $3 != ""
  ${AndIf} ${FileExists} "$3\Uninstall.exe"
    ; With _?= it runs where it is, so that it can be waited for. It can't delete itself then.
    ExecWait '"$3\Uninstall.exe" /S _?=$3'
    Delete "$3\Uninstall.exe"
    RMDir "$3"
  ${EndIf}
  ClearErrors
!macroend

; What was chosen for it is ticked again.
!macro OldChoices OLDNAME
  ReadRegStr $0 HKCU "${RUN}" "${OLDNAME}"
  ${If} $0 != ""
    !insertmacro SelectSection ${SecRun}
  ${EndIf}
  ${If} ${FileExists} "$DESKTOP\${OLDNAME}.lnk"
    !insertmacro SelectSection ${SecDesktop}
  ${EndIf}
!macroend

Section "${NAME}" SecMain
  SectionIn RO
  !insertmacro CloseApp
@REPLACE@
@ADD@
  SetOutPath "$INSTDIR"
  WriteUninstaller "$INSTDIR\Uninstall.exe"
  CreateShortcut "$SMPROGRAMS\${NAME}.lnk" "$INSTDIR\${NAME}.exe"
  WriteRegStr HKCU "${UNINSTALL}" "DisplayName" "${NAME}"
  WriteRegStr HKCU "${UNINSTALL}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINSTALL}" "DisplayIcon" "$INSTDIR\${NAME}.exe"
  WriteRegStr HKCU "${UNINSTALL}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINSTALL}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegStr HKCU "${UNINSTALL}" "QuietUninstallString" '"$INSTDIR\Uninstall.exe" /S'
  WriteRegDWORD HKCU "${UNINSTALL}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINSTALL}" "NoRepair" 1
  SectionGetSize ${SecMain} $0
  WriteRegDWORD HKCU "${UNINSTALL}" "EstimatedSize" $0
SectionEnd

Section /o "Start with Windows" SecRun
  WriteRegStr HKCU "${RUN}" "${NAME}" '"$INSTDIR\${NAME}.exe" --quiet'
SectionEnd

Section /o "Desktop shortcut" SecDesktop
  CreateShortcut "$DESKTOP\${NAME}.lnk" "$INSTDIR\${NAME}.exe"
SectionEnd

; An unticked box also undoes what an earlier install did.
Section "-Unticked"
  ${IfNot} ${SectionIsSelected} ${SecRun}
    DeleteRegValue HKCU "${RUN}" "${NAME}"
  ${EndIf}
  ${IfNot} ${SectionIsSelected} ${SecDesktop}
    Delete "$DESKTOP\${NAME}.lnk"
  ${EndIf}
SectionEnd

; An update starts with the choices made before.
Function .onInit
  ReadRegStr $0 HKCU "${RUN}" "${NAME}"
  ${If} $0 != ""
    !insertmacro SelectSection ${SecRun}
  ${EndIf}
  ${If} ${FileExists} "$DESKTOP\${NAME}.lnk"
    !insertmacro SelectSection ${SecDesktop}
  ${EndIf}
@CHOICES@
FunctionEnd

; Removes only what was installed.
Section "Uninstall"
  !insertmacro CloseApp
@REMOVE@
  Delete "$INSTDIR\Uninstall.exe"
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\${NAME}.lnk"
  Delete "$DESKTOP\${NAME}.lnk"
  DeleteRegValue HKCU "${RUN}" "${NAME}"
  DeleteRegKey HKCU "${UNINSTALL}"
  MessageBox MB_YESNO|MB_DEFBUTTON2 "Delete your ${NAME} settings and its saved data too?" /SD IDNO IDNO keep
    Delete "$APPDATA\${NAME}\settings.toml"
@DATA@
    RMDir "$APPDATA\${NAME}"
    Delete "$LOCALAPPDATA\${NAME}\log.txt"
    Delete "$LOCALAPPDATA\${NAME}\log.old.txt"
    Delete "$LOCALAPPDATA\${NAME}\state.json"
    RMDir /r "$LOCALAPPDATA\${NAME}\data"
    RMDir "$LOCALAPPDATA\${NAME}"
  keep:
SectionEnd
