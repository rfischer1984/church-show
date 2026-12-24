#!/usr/bin/env python3
"""Build both Windows setup formats from one MSI, using wixl and Zig on macOS.

No Windows registry or user library is touched on the build machine.
"""
import argparse, hashlib, json, os, shutil, subprocess, sys, uuid
from pathlib import Path
from xml.sax.saxutils import escape

ROOT = Path(__file__).resolve().parents[2]
NAMESPACE = uuid.UUID('c6ba485c-0a2a-44bf-b3e2-bdf166a9633d')
UPGRADE = '{' + str(uuid.uuid5(NAMESPACE, 'ChurchShow/windows/x64/alpha')).upper() + '}'

WINDOWS = os.name == 'nt'

def vs_vcvars():
    """vcvars64.bat of the newest Visual Studio (or Build Tools) with the C++ tools."""
    vswhere=Path(os.environ.get('ProgramFiles(x86)',r'C:\Program Files (x86)'))/'Microsoft Visual Studio/Installer/vswhere.exe'
    found=subprocess.run([str(vswhere),'-latest','-products','*','-requires','Microsoft.VisualStudio.Component.VC.Tools.x86.x64','-property','installationPath'],
                         capture_output=True,text=True).stdout.strip()
    if not found: raise SystemExit('Install Visual Studio Build Tools with the C++ workload')
    return Path(found)/'VC/Auxiliary/Build/vcvars64.bat'

def guid(name): return '{' + str(uuid.uuid5(NAMESPACE, name)).upper() + '}'
def run(*args):
    print('+', ' '.join(map(str,args)), flush=True)
    subprocess.run([str(a) for a in args],check=True,cwd=ROOT)
def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--version',required=True)
    parser.add_argument('--payload',type=Path,required=True)
    parser.add_argument('--tools',type=Path,default=ROOT/'.build-tools/msitools')
    parser.add_argument('--zig',type=Path,default=Path.home()/'.local/share/zig-macos-aarch64-0.13.0/zig')
    parser.add_argument('--wix',type=Path,default=Path(os.environ.get('LOCALAPPDATA',''))/'ChurchShowBuild/tools/wix/wix.exe',
                        help='WiX 5 (Windows only): dotnet tool install wix --version 5.0.2 --tool-path <folder>')
    args=parser.parse_args()
    payload=args.payload.resolve(); version=args.version
    if len(version.split('.'))!=3 or not all(x.isdigit() for x in version.split('.')): raise SystemExit('Use a numeric three-part MSI version')
    required=['Church Show.exe','WebView2Loader.dll','libmpv-2.dll','Church Show.ico','README.txt','CHANGELOG.md','THIRD_PARTY.md','cs_listen.dll']
    for name in required:
        if not (payload/name).is_file(): raise SystemExit('Missing payload: '+name)
    runtime=ROOT/'.build-tools/downloads/MicrosoftEdgeWebview2Setup.exe'
    if not runtime.is_file(): raise SystemExit('Download MicrosoftEdgeWebview2Setup.exe using tools/package-windows-installers.sh first')
    out=ROOT/'dist/windows'; build=out/f'.installer-build-{version}-alpha'; build.mkdir(parents=True,exist_ok=True)
    name=f'Church-Show-{version}-alpha-windows-x64'
    msi=out/(name+'.msi'); setup=out/(name+'-Setup.exe')
    product=guid('product/'+version+'/alpha')
    components=[]; references=[]
    registry_key = r"Software\Church Show\Installer\Files"
    for i,file in enumerate(required):
        comp=f'Payload{i}'
        remove_folder = '<RemoveFolder Id="RemoveInstallDir" On="uninstall" />' if i == 0 else ''
        components.append(f'            <Component Id="{comp}" Guid="{guid("file/"+file)}" Win64="yes"><File Id="File{i}" Source="{escape(str(payload/file))}" KeyPath="no" />{remove_folder}<RegistryValue Root="HKCU" Key="Software\\Church Show\\Installer\\Files" Name="{comp}" Type="integer" Value="1" KeyPath="yes" /></Component>')
        references.append(f'      <ComponentRef Id="{comp}" />')
    source=(ROOT/'tools/windows/installer.wxs.in').read_text()
    fields={'PRODUCT_CODE':product,'UPGRADE_CODE':UPGRADE,'VERSION':version,'PAYLOAD':escape(str(payload)),
            'START_GUID':guid('StartMenu/top'),'DESKTOP_GUID':guid('Desktop'),'ASSOCIATIONS_GUID':guid('FileAssociations'),
            'FILE_COMPONENTS':'\n'.join(components),'COMPONENT_REFS':'\n'.join(references)}
    for key,value in fields.items():source=source.replace('@'+key+'@',value)
    wxs=build/'ChurchShow.wxs';wxs.write_text(source)
    if WINDOWS:
        # WiX 5 reads the same file once converted from the WiX 3 form wixl takes.
        subprocess.run([str(args.wix),'convert',str(wxs)],cwd=ROOT)
        run(args.wix,'build','-arch','x64','-o',msi,wxs)
    else:
        wixl=args.tools.resolve()/'bin/wixl'
        run(wixl,'-a','x64','-o',msi,wxs)
    # Native resources keep the MSI and Microsoft's bootstrapper byte-for-byte intact.
    manifest=build/'setup.manifest'
    manifest.write_text('''<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
<assemblyIdentity version="1.0.0.0" processorArchitecture="amd64" name="ChurchShow.Setup" type="win32"/>
<description>Church Show Setup</description>
<trustInfo xmlns="urn:schemas-microsoft-com:asm.v3"><security><requestedPrivileges><requestedExecutionLevel level="asInvoker" uiAccess="false"/></requestedPrivileges></security></trustInfo>
<compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1"><application><supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/></application></compatibility>
</assembly>''')
    (build/'setup-version.h').write_text(f'#define CS_VERSION L"{version}"\n')
    resource=build/'setup.rc'; numeric=version.replace('.',',')+',0'
    # Resource files accept forward slashes; double quotes in paths cannot occur in our generated paths.
    def rcpath(p):return str(p.resolve()).replace('\\','/').replace('"','\\"')
    resource.write_text(f'''#define RT_MANIFEST 24
1 ICON "{rcpath(payload/'Church Show.ico')}"
1 RT_MANIFEST "{rcpath(manifest)}"
101 RCDATA "{rcpath(msi)}"
102 RCDATA "{rcpath(runtime)}"
1 VERSIONINFO
 FILEVERSION {numeric}
 PRODUCTVERSION {numeric}
 FILEFLAGSMASK 0x3fL
 FILEFLAGS 0x2L
 FILEOS 0x40004L
 FILETYPE 0x1L
BEGIN
 BLOCK "StringFileInfo"
 BEGIN
  BLOCK "040904b0"
  BEGIN
   VALUE "CompanyName", "Raymond Fischer\\0"
   VALUE "FileDescription", "Church Show Setup\\0"
   VALUE "FileVersion", "{version} alpha\\0"
   VALUE "ProductName", "Church Show\\0"
   VALUE "ProductVersion", "{version} alpha\\0"
   VALUE "OriginalFilename", "{setup.name}\\0"
  END
 END
 BLOCK "VarFileInfo"
 BEGIN
  VALUE "Translation", 0x409, 1200
 END
END
''')
    res=build/'setup.res'
    if WINDOWS:
        # Microsoft's own compiler and resource compiler, from Visual Studio's x64 tools.
        vcvars=vs_vcvars()
        cmd=(f'call "{vcvars}" >nul && rc /nologo /fo "{res}" "{resource}" && '
             f'cl /nologo /O1 /W3 /WX /D_CRT_SECURE_NO_WARNINGS /I "{build}" /Fo"{build/"setup.obj"}" '
             f'"{ROOT/"tools/windows/setup.c"}" "{res}" /Fe"{setup}" '
             f'/link /SUBSYSTEM:WINDOWS msi.lib ole32.lib shell32.lib advapi32.lib user32.lib')
        print('+',cmd,flush=True)
        subprocess.run(cmd,shell=True,check=True,cwd=ROOT)
    else:
        run(args.tools.resolve()/'bin/llvm-rc','/fo'+str(res.relative_to(ROOT)),resource.relative_to(ROOT))
        obj=build/'setup-resource.obj'
        run(args.tools.resolve()/'bin/llvm-cvtres','/machine:x64','/out:'+str(obj.relative_to(ROOT)),res.relative_to(ROOT))
        run(args.zig,'cc','-target','x86_64-windows-gnu','-Os','-municode','-Wl,--subsystem,windows','-Wall','-Wextra','-Werror',
            '-I',build,ROOT/'tools/windows/setup.c',obj,'-lmsi','-lole32','-lshell32','-ladvapi32','-luser32','-o',setup)
    record={'version':version,'channel':'alpha','architecture':'x64','product_code':product,'upgrade_code':UPGRADE,
            'payload':{p:hashlib.sha256((payload/p).read_bytes()).hexdigest() for p in required},
            'artifacts':{p.name:hashlib.sha256(p.read_bytes()).hexdigest() for p in [msi,setup]},
            'runtime_bootstrapper_sha256':hashlib.sha256(runtime.read_bytes()).hexdigest(),
            'verified_on_windows':False}
    (out/(name+'-installer-manifest.json')).write_text(json.dumps(record,indent=2)+'\n')
    checksums=out/(name+'-SHA256.txt')
    files=[msi,setup,out/(name+'.zip')]
    checksums.write_text(''.join(hashlib.sha256(p.read_bytes()).hexdigest()+'  '+p.name+'\n' for p in files if p.exists()))
    print(f'Built:\n  {msi}\n  {setup}\n  {checksums}')
if __name__=='__main__':main()
