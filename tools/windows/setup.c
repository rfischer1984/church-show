// One Windows Installer product underneath both downloads. Developer: Raymond Fischer.
#define UNICODE
#define _UNICODE
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <msi.h>
#include <shellapi.h>
#include <objbase.h>
#include <stdio.h>
#include <wchar.h>
#include "setup-version.h"

static BOOL silent = FALSE;
static BOOL passive = FALSE;
static void report(const wchar_t *message, UINT flags) {
    if (!silent) MessageBoxW(NULL, message, L"Church Show Setup", flags | MB_SETFOREGROUND);
}
static BOOL webview_present(void) {
    const wchar_t *key = L"Software\\Microsoft\\EdgeUpdate\\Clients\\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}";
    const HKEY roots[] = {HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
    const REGSAM views[] = {KEY_WOW64_64KEY, KEY_WOW64_32KEY};
    for (int r=0; r<2; ++r) for (int v=0; v<2; ++v) {
        HKEY h; wchar_t value[128] = {0}; DWORD length = sizeof(value), type;
        if (RegOpenKeyExW(roots[r],key,0,KEY_QUERY_VALUE|views[v],&h) == ERROR_SUCCESS) {
            LSTATUS status = RegQueryValueExW(h,L"pv",NULL,&type,(BYTE*)value,&length);
            RegCloseKey(h); value[127]=0;
            if (status == ERROR_SUCCESS && type == REG_SZ && value[0] && wcscmp(value,L"0.0.0.0")) return TRUE;
        }
    }
    return FALSE;
}
static BOOL extract_resource(int id, const wchar_t *path) {
    HRSRC resource = FindResourceW(NULL,MAKEINTRESOURCEW(id),RT_RCDATA);
    if (!resource) return FALSE;
    DWORD size=SizeofResource(NULL,resource), written=0;
    const void *data = LockResource(LoadResource(NULL,resource));
    if (!data || !size) return FALSE;
    HANDLE file=CreateFileW(path,GENERIC_WRITE,0,NULL,CREATE_NEW,FILE_ATTRIBUTE_NORMAL,NULL);
    if (file == INVALID_HANDLE_VALUE) return FALSE;
    BOOL ok = WriteFile(file,data,size,&written,NULL) && written==size && FlushFileBuffers(file);
    CloseHandle(file); return ok;
}
static DWORD run_runtime(const wchar_t *exe) {
    wchar_t command[32768];
    if (swprintf(command,32768,L"\"%ls\" /silent /install",exe) < 0) return ERROR_BUFFER_OVERFLOW;
    STARTUPINFOW si={0}; si.cb=sizeof(si); PROCESS_INFORMATION pi={0};
    if (!CreateProcessW(exe,command,NULL,NULL,FALSE,0,NULL,NULL,&si,&pi)) return GetLastError();
    WaitForSingleObject(pi.hProcess,INFINITE);
    DWORD code; GetExitCodeProcess(pi.hProcess,&code); CloseHandle(pi.hThread); CloseHandle(pi.hProcess);
    return code;
}
int WINAPI wWinMain(HINSTANCE instance,HINSTANCE previous,PWSTR command,int show) {
    (void)instance; (void)previous; (void)command; (void)show;
    int argc=0; wchar_t **argv=CommandLineToArgvW(GetCommandLineW(),&argc);
    for (int i=1; argv && i<argc; ++i) {
        if (!_wcsicmp(argv[i],L"/quiet")) silent=TRUE;
        else if (!_wcsicmp(argv[i],L"/passive")) passive=TRUE;
        else if (!_wcsicmp(argv[i],L"/?") || !_wcsicmp(argv[i],L"/help")) {
            report(L"Church Show " CS_VERSION L" alpha Setup\n\nRun normally for interactive installation.\n/quiet: unattended installation\n/passive: progress only\n\nUninstall using Windows Settings > Apps.\nProjects and media are kept.",MB_OK|MB_ICONINFORMATION);
            LocalFree(argv); return 0;
        } else {
            report(L"Unknown setup argument. Run Setup.exe /? for usage.",MB_OK|MB_ICONERROR);
            LocalFree(argv); return ERROR_INVALID_PARAMETER;
        }
    }
    if (argv) LocalFree(argv);
    if (!silent && !passive && MessageBoxW(NULL,L"Install Church Show " CS_VERSION L" alpha for your Windows account?\n\nStart menu and desktop shortcuts will be created.\nYou can uninstall it later from Windows Settings > Apps.\nYour saved projects and media will be kept.",L"Church Show Setup",MB_OKCANCEL|MB_ICONINFORMATION|MB_SETFOREGROUND)!=IDOK) return ERROR_INSTALL_USEREXIT;
    wchar_t temp[MAX_PATH], folder[MAX_PATH], msi[MAX_PATH], runtime[MAX_PATH];
    GUID guid; wchar_t id[40];
    if (FAILED(CoCreateGuid(&guid)) || !StringFromGUID2(&guid,id,40)) return ERROR_GEN_FAILURE;
    DWORD len=GetTempPathW(MAX_PATH,temp);
    if (!len || len >= MAX_PATH || swprintf(folder,MAX_PATH,L"%lsChurchShow-%ls",temp,id)<0 || !CreateDirectoryW(folder,NULL)) {
        report(L"Setup could not create its temporary folder.",MB_OK|MB_ICONERROR); return ERROR_WRITE_FAULT;
    }
    swprintf(msi,MAX_PATH,L"%ls\\ChurchShow.msi",folder);
    swprintf(runtime,MAX_PATH,L"%ls\\MicrosoftEdgeWebview2Setup.exe",folder);
    DWORD result=ERROR_SUCCESS;
    if (!webview_present()) {
        if (!silent && MessageBoxW(NULL,L"Church Show needs Microsoft Edge WebView2 Runtime.\n\nSetup will install it from Microsoft before installing Church Show. An internet connection is needed. Continue?",L"Church Show Setup",MB_OKCANCEL|MB_ICONINFORMATION|MB_SETFOREGROUND)!=IDOK) {
            result=ERROR_INSTALL_USEREXIT; goto done;
        }
        if (!extract_resource(102,runtime)) { result=ERROR_WRITE_FAULT; goto failed; }
        result=run_runtime(runtime);
        if (!webview_present()) {
            report(L"Microsoft Edge WebView2 Runtime could not be installed.\n\nCheck your internet connection and run Setup again.\nYou can also install WebView2 from:\nhttps://developer.microsoft.com/microsoft-edge/webview2/",MB_OK|MB_ICONERROR);
            if (result==ERROR_SUCCESS) result=ERROR_INSTALL_FAILURE;
            goto done;
        }
    }
    if (!extract_resource(101,msi)) { result=ERROR_WRITE_FAULT; goto failed; }
    MsiSetInternalUI(silent ? INSTALLUILEVEL_NONE : passive ? INSTALLUILEVEL_BASIC : INSTALLUILEVEL_FULL,NULL);
    // Keep the diagnostic log in LOCALAPPDATA, outside this disposable extraction folder.
    wchar_t logdir[MAX_PATH], logfile[MAX_PATH];
    if (GetEnvironmentVariableW(L"LOCALAPPDATA",logdir,MAX_PATH) && wcslen(logdir)<MAX_PATH-32) {
        wcscat(logdir,L"\\Church Show"); CreateDirectoryW(logdir,NULL);
        wcscat(logdir,L"\\Logs"); CreateDirectoryW(logdir,NULL);
        swprintf(logfile,MAX_PATH,L"%ls\\setup.log",logdir);
        MsiEnableLogW(INSTALLLOGMODE_FATALEXIT|INSTALLLOGMODE_ERROR|INSTALLLOGMODE_WARNING|INSTALLLOGMODE_INFO|INSTALLLOGMODE_VERBOSE,logfile,INSTALLLOGATTRIBUTES_FLUSHEACHLINE);
    }
    result=MsiInstallProductW(msi,L"REBOOT=ReallySuppress");
    if (result!=ERROR_SUCCESS && result!=ERROR_SUCCESS_REBOOT_REQUIRED && result!=ERROR_INSTALL_USEREXIT) goto failed;
    if (!silent && !passive && (result==ERROR_SUCCESS || result==ERROR_SUCCESS_REBOOT_REQUIRED))
        report(result==ERROR_SUCCESS ? L"Church Show is installed.\n\nOpen it from the desktop shortcut or Start menu.\n\nUninstall it using Settings > Apps." : L"Church Show is installed. Please restart Windows before opening it.",MB_OK|MB_ICONINFORMATION);
    goto done;
failed: {
    wchar_t message[512];
    swprintf(message,512,L"Church Show setup could not finish (Windows error %lu).\n\nClose Church Show and try again.\nIf an installation log was created, it is in:\n%%LOCALAPPDATA%%\\Church Show\\Logs\\setup.log",result);
    report(message,MB_OK|MB_ICONERROR);
}
done:
    DeleteFileW(runtime); DeleteFileW(msi); RemoveDirectoryW(folder);
    return (int)result;
}
