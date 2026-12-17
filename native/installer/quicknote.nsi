; Installer of the Rust app, for one user, without administrator rights: the computers of a
; school seldom give them. It lives apart from the old Electron app, its shortcuts and its data.
; Built by construire.ps1, which gives STAGE (the files to install), ICON, VERSION and OUT.

Unicode true
SetCompressor /SOLID lzma
RequestExecutionLevel user
ManifestDPIAware true

; A trial build gives other names, so as to leave the real installation alone.
!ifndef NAME
  !define NAME "QuickNote Rust"
!endif
!ifndef KEY
  !define KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\QuickNoteRust"
!endif
!define PROGRAM "QuickNote.exe"

Name "${NAME}"
OutFile "${OUT}"
; Always this folder: the uninstaller removes it whole, so it must hold nothing else.
InstallDir "$LOCALAPPDATA\Programs\${NAME}"
BrandingText "QuickNote ${VERSION}"

VIProductVersion "${VERSION}.0"
VIAddVersionKey /LANG=1036 "ProductName" "${NAME}"
VIAddVersionKey /LANG=1036 "FileDescription" "Installation de ${NAME}"
VIAddVersionKey /LANG=1036 "FileVersion" "${VERSION}"
VIAddVersionKey /LANG=1036 "ProductVersion" "${VERSION}"

!include "MUI2.nsh"
!include "LogicLib.nsh"
!include "FileFunc.nsh"
!define MUI_ICON "${ICON}"
!define MUI_UNICON "${ICON}"
!define MUI_ABORTWARNING
!define MUI_WELCOMEPAGE_TEXT "QuickNote va être installé pour toi seul, sans droits d'administrateur.$\r$\n$\r$\nTes cours et tes réglages seront rangés dans ton dossier « ${NAME} » de AppData. L'ancienne application QuickNote et ses données ne sont pas touchées."
!define MUI_FINISHPAGE_RUN "$INSTDIR\${PROGRAM}"
!define MUI_FINISHPAGE_RUN_TEXT "Ouvrir QuickNote"
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "French"

; An open QuickNote keeps its program locked, perhaps near the clock without its window.
!macro WaitClosed FILE
  ${If} ${FileExists} "${FILE}"
    ClearErrors
    Delete "${FILE}"
    ${While} ${Errors}
      MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "QuickNote est encore ouvert, peut-être en icône près de l'horloge. Ferme-le, puis clique sur Recommencer." /SD IDCANCEL IDRETRY +2
      Abort
      ClearErrors
      Delete "${FILE}"
    ${EndWhile}
  ${EndIf}
!macroend

; Started by QuickNote itself with /MISEAJOUR: silent, it waits for the app to end, keeps the
; version before aside, opens the new one and puts the former back if the new one does not open.
Var Update
!define FORMER "QuickNote.precedent.exe"

Function .onInit
  StrCpy $Update 0
  ${GetParameters} $0
  ClearErrors
  ${GetOptions} $0 "/MISEAJOUR" $1
  ${IfNot} ${Errors}
    StrCpy $Update 1
  ${EndIf}
FunctionEnd

; The app that asked is ending: its program frees itself within a few seconds. A running program
; can be renamed but not deleted, so a copy is kept and the original deleted once it has ended.
Function SetFormerAside
  Delete "$INSTDIR\${FORMER}"
  CopyFiles /SILENT "$INSTDIR\${PROGRAM}" "$INSTDIR\${FORMER}"
  StrCpy $2 0
  ${Do}
    ClearErrors
    Delete "$INSTDIR\${PROGRAM}"
    ${IfNot} ${Errors}
      Return
    ${EndIf}
    IntOp $2 $2 + 1
    ${If} $2 > 60
      Delete "$INSTDIR\${FORMER}"
      Abort
    ${EndIf}
    Sleep 500
  ${Loop}
FunctionEnd

; The new version says it opened by writing demarrage.ok beside it; without a word in 90 seconds,
; and if it is not running, the former comes back.
Function OpenNew
  Delete "$INSTDIR\demarrage.ok"
  Exec '"$INSTDIR\${PROGRAM}" --apres-mise-a-jour'
  StrCpy $2 0
  ${Do}
    ${If} ${FileExists} "$INSTDIR\demarrage.ok"
      Delete "$INSTDIR\demarrage.ok"
      Delete "$INSTDIR\${FORMER}"
      Return
    ${EndIf}
    IntOp $2 $2 + 1
    ${If} $2 > 90
      ${ExitDo}
    ${EndIf}
    Sleep 1000
  ${Loop}
  ClearErrors
  Delete "$INSTDIR\${PROGRAM}"
  ${IfNot} ${Errors}
    Rename "$INSTDIR\${FORMER}" "$INSTDIR\${PROGRAM}"
    Exec '"$INSTDIR\${PROGRAM}"'
  ${EndIf}
FunctionEnd

Section "QuickNote"
  SetOutPath "$INSTDIR"
  ${If} $Update == 1
  ${AndIf} ${FileExists} "$INSTDIR\${PROGRAM}"
    Call SetFormerAside
  ${Else}
    !insertmacro WaitClosed "$INSTDIR\${PROGRAM}"
    Delete "$INSTDIR\${FORMER}"
  ${EndIf}
  ; A new version replaces the program and what it brings, never the data, kept elsewhere.
  RMDir /r "$INSTDIR\server"
  RMDir /r "$INSTDIR\licences"
  File /r "${STAGE}\*.*"

  CreateShortcut "$SMPROGRAMS\${NAME}.lnk" "$INSTDIR\${PROGRAM}"
  ; An update does not bring back a shortcut the person took off the desktop.
  ${If} $Update == 0
    CreateShortcut "$DESKTOP\${NAME}.lnk" "$INSTDIR\${PROGRAM}"
  ${EndIf}

  WriteUninstaller "$INSTDIR\Desinstaller.exe"
  WriteRegStr HKCU "${KEY}" "DisplayName" "${NAME}"
  WriteRegStr HKCU "${KEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${KEY}" "Publisher" "QuickNote"
  WriteRegStr HKCU "${KEY}" "DisplayIcon" "$INSTDIR\${PROGRAM}"
  WriteRegStr HKCU "${KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${KEY}" "UninstallString" '"$INSTDIR\Desinstaller.exe"'
  WriteRegStr HKCU "${KEY}" "QuietUninstallString" '"$INSTDIR\Desinstaller.exe" /S'
  WriteRegDWORD HKCU "${KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${KEY}" "NoRepair" 1
  ${GetSize} "$INSTDIR" "/S=0K" $0 $1 $2
  WriteRegDWORD HKCU "${KEY}" "EstimatedSize" $0
  ${If} $Update == 1
    Call OpenNew
  ${EndIf}
SectionEnd

Section "Uninstall"
  !insertmacro WaitClosed "$INSTDIR\${PROGRAM}"
  Delete "$SMPROGRAMS\${NAME}.lnk"
  Delete "$DESKTOP\${NAME}.lnk"
  DeleteRegKey HKCU "${KEY}"
  ; The data in AppData stay: cours, cartes, réglages and PP-StructureV3 if it was installed.
  RMDir /r "$INSTDIR"
SectionEnd

