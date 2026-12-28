Unicode true
SetCompressor /SOLID lzma
!include "x64.nsh"

!define WEBVIEW_KEY "Software\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}"
!define APP_NAME "HF Access Desk"
!define EXE_NAME "HF Access Desk.exe"
!define UNINSTALL_EXE "Uninstall HF Access Desk.exe"
!define APP_GUID "99210595-07e8-5c06-8862-4a550d110974"
!define INSTALL_KEY "Software\${APP_GUID}"
!define UNINSTALL_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\${APP_GUID}"

!define MULTIUSER_EXECUTIONLEVEL Highest
!define MULTIUSER_MUI
!define MULTIUSER_INSTALLMODE_DEFAULT_CURRENTUSER
!define MULTIUSER_INSTALLMODE_COMMANDLINE
!define MULTIUSER_USE_PROGRAMFILES64
!define MULTIUSER_INSTALLMODE_INSTDIR "${APP_NAME}"
!define MULTIUSER_INSTALLMODE_INSTDIR_REGISTRY_KEY "${INSTALL_KEY}"
!define MULTIUSER_INSTALLMODE_INSTDIR_REGISTRY_VALUENAME "InstallLocation"
!define MULTIUSER_INSTALLMODE_DEFAULT_REGISTRY_KEY "${INSTALL_KEY}"
!define MULTIUSER_INSTALLMODE_DEFAULT_REGISTRY_VALUENAME "InstallLocation"
!include "MultiUser.nsh"

Name "${APP_NAME}"
OutFile "${OUTPUT}"
InstallDir "$LOCALAPPDATA\Programs\${APP_NAME}"
ShowInstDetails show

VIProductVersion "${APP_VERSION}.0"
VIAddVersionKey "ProductName" "${APP_NAME}"
VIAddVersionKey "FileDescription" "${APP_NAME} Setup"
VIAddVersionKey "FileVersion" "${APP_VERSION}"
VIAddVersionKey "ProductVersion" "${APP_VERSION}"
VIAddVersionKey "CompanyName" "samanjoy2"
VIAddVersionKey "LegalCopyright" "Copyright (c) HF Access Desk contributors"

!define MUI_ICON "..\build\app-icon-v2.ico"
!define MUI_UNICON "..\build\app-icon-v2.ico"
!define MUI_FINISHPAGE_RUN
!define MUI_FINISHPAGE_RUN_TEXT "Launch HF Access Desk"
!define MUI_FINISHPAGE_RUN_FUNCTION LaunchApp
!insertmacro MUI_PAGE_WELCOME
!insertmacro MULTIUSER_PAGE_INSTALLMODE
!define MUI_PAGE_CUSTOMFUNCTION_PRE DirectoryPre
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

Function .onInit
    ${IfNot} ${RunningX64}
        MessageBox MB_OK|MB_ICONSTOP "HF Access Desk requires 64-bit Windows." /SD IDOK
        Abort
    ${EndIf}
    SetRegView 64
    Call CheckWebView
    !insertmacro MULTIUSER_INIT
FunctionEnd

Function CheckWebView
    SetRegView 32
    ReadRegStr $0 HKLM "${WEBVIEW_KEY}" "pv"
    ReadRegStr $1 HKCU "${WEBVIEW_KEY}" "pv"
    SetRegView 64
    ${If} $0 != ""
    ${AndIf} $0 != "0.0.0.0"
        Return
    ${EndIf}
    ${If} $1 != ""
    ${AndIf} $1 != "0.0.0.0"
        Return
    ${EndIf}
    MessageBox MB_YESNO|MB_ICONINFORMATION "HF Access Desk requires the Microsoft Edge WebView2 Runtime. Open Microsoft's download page?" /SD IDNO IDNO cancel
    ExecShell "open" "https://developer.microsoft.com/microsoft-edge/webview2/#download"
cancel:
    Abort
FunctionEnd

Function DirectoryPre
    ReadRegStr $0 SHCTX "${INSTALL_KEY}" "InstallLocation"
    ${If} $0 != ""
    ${AndIf} ${FileExists} "$0\${UNINSTALL_EXE}"
        StrCpy $INSTDIR $0
        Abort
    ${EndIf}
FunctionEnd

Function LaunchApp
    ; Explorer uses the signed-in user's normal desktop token.
    ExecShell "open" "$WINDIR\explorer.exe" '"$INSTDIR\${EXE_NAME}"' SW_SHOWNORMAL
FunctionEnd

Section "HF Access Desk"
    ReadRegStr $0 SHCTX "${INSTALL_KEY}" "InstallLocation"
    ${If} $0 != ""
    ${AndIf} ${FileExists} "$0\${UNINSTALL_EXE}"
        StrCpy $INSTDIR $0
    ${EndIf}

    IfFileExists "$INSTDIR\${EXE_NAME}" 0 ready
retry:
    ClearErrors
    Rename "$INSTDIR\${EXE_NAME}" "$INSTDIR\hf-access-desk.previous"
    IfErrors 0 ready
    MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "Close HF Access Desk, then choose Retry." /SD IDCANCEL IDRETRY retry
    Abort

ready:
    SetOutPath "$INSTDIR"
    ClearErrors
    File "/oname=${EXE_NAME}" "${APP_BINARY}"
    IfErrors installFailed
    WriteUninstaller "$INSTDIR\${UNINSTALL_EXE}"
    IfErrors installFailed
    Delete "$INSTDIR\hf-access-desk.previous"

    ; Remove the files shipped by the earlier Electron installer from this app's directory.
    ReadRegStr $0 SHCTX "${INSTALL_KEY}" "InstallLocation"
    ${If} $0 == $INSTDIR
    ${AndIf} ${FileExists} "$INSTDIR\resources\app.asar"
        Delete "$INSTDIR\chrome_100_percent.pak"
        Delete "$INSTDIR\chrome_200_percent.pak"
        Delete "$INSTDIR\d3dcompiler_47.dll"
        Delete "$INSTDIR\dxcompiler.dll"
        Delete "$INSTDIR\dxil.dll"
        Delete "$INSTDIR\ffmpeg.dll"
        Delete "$INSTDIR\icudtl.dat"
        Delete "$INSTDIR\LICENSE.electron.txt"
        Delete "$INSTDIR\LICENSES.chromium.html"
        Delete "$INSTDIR\resources.pak"
        Delete "$INSTDIR\snapshot_blob.bin"
        Delete "$INSTDIR\v8_context_snapshot.bin"
        Delete "$INSTDIR\vk_swiftshader_icd.json"
        Delete "$INSTDIR\vk_swiftshader.dll"
        Delete "$INSTDIR\vulkan-1.dll"
        Delete "$INSTDIR\resources\app.asar"
        Delete "$INSTDIR\resources\app-update.yml"
        Delete "$INSTDIR\resources\elevate.exe"
        Delete "$INSTDIR\locales\*.pak"
        RMDir "$INSTDIR\resources"
        RMDir "$INSTDIR\locales"
    ${EndIf}

    ExecWait '"$INSTDIR\${EXE_NAME}" --create-shortcut "$SMPROGRAMS\${APP_NAME}.lnk"' $0
    ${If} $0 != 0
        CreateShortCut "$SMPROGRAMS\${APP_NAME}.lnk" "$INSTDIR\${EXE_NAME}"
    ${EndIf}
    ExecWait '"$INSTDIR\${EXE_NAME}" --create-shortcut "$DESKTOP\${APP_NAME}.lnk"' $0
    ${If} $0 != 0
        CreateShortCut "$DESKTOP\${APP_NAME}.lnk" "$INSTDIR\${EXE_NAME}"
    ${EndIf}

    WriteRegStr SHCTX "${INSTALL_KEY}" "InstallLocation" "$INSTDIR"
    WriteRegStr SHCTX "${UNINSTALL_KEY}" "DisplayName" "${APP_NAME}"
    WriteRegStr SHCTX "${UNINSTALL_KEY}" "DisplayVersion" "${APP_VERSION}"
    WriteRegStr SHCTX "${UNINSTALL_KEY}" "Publisher" "samanjoy2"
    WriteRegStr SHCTX "${UNINSTALL_KEY}" "InstallLocation" "$INSTDIR"
    WriteRegStr SHCTX "${UNINSTALL_KEY}" "DisplayIcon" "$INSTDIR\${EXE_NAME},0"
    WriteRegStr SHCTX "${UNINSTALL_KEY}" "UninstallString" '"$INSTDIR\${UNINSTALL_EXE}" /$MultiUser.InstallMode'
    WriteRegStr SHCTX "${UNINSTALL_KEY}" "QuietUninstallString" '"$INSTDIR\${UNINSTALL_EXE}" /$MultiUser.InstallMode /S'
    WriteRegStr SHCTX "Software\Classes\hf-access-desk" "" "URL:HF Access Desk"
    WriteRegStr SHCTX "Software\Classes\hf-access-desk" "URL Protocol" ""
    WriteRegStr SHCTX "Software\Classes\hf-access-desk\shell\open\command" "" '"$INSTDIR\${EXE_NAME}" "%1"'
    WriteRegDWORD SHCTX "${UNINSTALL_KEY}" "NoModify" 1
    WriteRegDWORD SHCTX "${UNINSTALL_KEY}" "NoRepair" 1
    Goto done

installFailed:
    IfFileExists "$INSTDIR\hf-access-desk.previous" 0 noPrevious
    Delete "$INSTDIR\${EXE_NAME}"
    Rename "$INSTDIR\hf-access-desk.previous" "$INSTDIR\${EXE_NAME}"
noPrevious:
    MessageBox MB_OK|MB_ICONSTOP "HF Access Desk could not be installed. Check folder permissions and available disk space." /SD IDOK
    Abort
done:
SectionEnd

Function un.onInit
    SetRegView 64
    !insertmacro MULTIUSER_UNINIT
FunctionEnd

Section "Uninstall"
    Delete "$INSTDIR\${EXE_NAME}"
    IfFileExists "$INSTDIR\${EXE_NAME}" 0 removed
    MessageBox MB_OK|MB_ICONEXCLAMATION "Close HF Access Desk before uninstalling it." /SD IDOK
    Abort
removed:
    Delete "$SMPROGRAMS\${APP_NAME}.lnk"
    Delete "$DESKTOP\${APP_NAME}.lnk"
    Delete "$INSTDIR\${UNINSTALL_EXE}"
    DeleteRegKey SHCTX "${INSTALL_KEY}"
    DeleteRegKey SHCTX "${UNINSTALL_KEY}"
    DeleteRegKey SHCTX "Software\Classes\hf-access-desk"
    RMDir "$INSTDIR"
SectionEnd
