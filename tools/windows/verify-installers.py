#!/usr/bin/env python3
"""Read-only structural and payload checks. Does not substitute for a Windows test."""
import argparse, hashlib, json, struct, subprocess, tempfile
from pathlib import Path
ROOT=Path(__file__).resolve().parents[2]
def digest(data): return hashlib.sha256(data).hexdigest()
def pe(data):
    assert data[:2]==b'MZ'
    header=struct.unpack_from('<I',data,0x3c)[0]; assert data[header:header+4]==b'PE\0\0'
    machine,sections=struct.unpack_from('<HH',data,header+4)
    optsize=struct.unpack_from('<H',data,header+20)[0]; opt=header+24
    assert machine==0x8664 and struct.unpack_from('<H',data,opt)[0]==0x20b,'Not an x64 PE executable'
    assert struct.unpack_from('<H',data,opt+68)[0]==2,'Not a GUI executable'
    def offset(rva):
        for i in range(sections):
            at=opt+optsize+i*40
            size,base,rawsize,raw=struct.unpack_from('<IIII',data,at+8)
            if base<=rva<base+max(size,rawsize):return raw+rva-base
        raise AssertionError('Invalid PE RVA')
    return opt,offset

def resource(data,kind,identifier):
    opt,offset=pe(data); base=offset(struct.unpack_from('<I',data,opt+112+16)[0])
    def entries(at):
        named,number=struct.unpack_from('<HH',data,base+at+12)
        return [struct.unpack_from('<II',data,base+at+16+i*8) for i in range(named+number)]
    at=0
    for wanted in (kind,identifier):
        matches=[child for name,child in entries(at) if name==wanted]
        assert len(matches)==1 and matches[0]&0x80000000
        at=matches[0]&0x7fffffff
    language=entries(at);assert language
    entry=language[0][1];assert not entry&0x80000000
    rva,size=struct.unpack_from('<II',data,base+entry)
    start=offset(rva); return data[start:start+size]

def main():
    parser=argparse.ArgumentParser(description=__doc__);parser.add_argument('--version',required=True);args=parser.parse_args()
    version=args.version; name=f'Church-Show-{version}-alpha-windows-x64';out=ROOT/'dist/windows';payload=out/name
    msi=out/(name+'.msi');setup=out/(name+'-Setup.exe');tools=ROOT/'.build-tools/msitools/bin'
    record=json.loads((out/(name+'-installer-manifest.json')).read_text())
    def table(name):
        text=subprocess.check_output([str(tools/'msiinfo'),'export',str(msi),name],text=True)
        lines=text.splitlines();keys=lines[0].split('\t')
        return [dict(zip(keys,line.split('\t'))) for line in lines[3:] if line]
    properties={row['Property']:row['Value'] for row in table('Property')}
    assert properties['ProductVersion']==version and properties['ProductCode']==record['product_code']
    assert properties.get('ALLUSERS','')=='' and properties['LIMITUI']=='1' and properties['ARPNOMODIFY']=='1'
    dirs={row['Directory']:row for row in table('Directory')}
    assert dirs['INSTALLDIR']['Directory_Parent']=='ProgramsFolder'
    assert dirs['ProgramsFolder']['Directory_Parent']=='LocalAppDataFolder'
    registries={row['Registry']:row for row in table('Registry')}
    assert all(row['Root']=='1' for row in registries.values()),'Unexpected machine-wide registry writes'
    for component in table('Component'):
        assert int(component['Attributes'])&256 and int(component['Attributes'])&4
        assert registries[component['KeyPath']]['Root']=='1'
    sequence={row['Action']:int(row['Sequence']) for row in table('InstallExecuteSequence')}
    assert sequence['InstallInitialize']<sequence['RemoveExistingProducts']<sequence['InstallFiles']<sequence['InstallFinalize']
    # Two shortcuts: Start menu (straight in Programs, no folder) and desktop; no Uninstall shortcut.
    shortcuts={row['Shortcut']:row for row in table('Shortcut')};assert set(shortcuts)=={'StartMenuShortcut','DesktopAppShortcut'},shortcuts
    assert shortcuts['StartMenuShortcut']['Directory_']=='ProgramMenuFolder'
    upgrades=table('Upgrade');assert len(upgrades)==2 and all(r['UpgradeCode']==record['upgrade_code'] for r in upgrades)
    assert any(int(r['Attributes'])&2 for r in upgrades),'No downgrade protection'
    conditions=table('LaunchCondition');assert any('WEBVIEW2_USER' in r['Condition'] and r['Condition'].startswith('Installed OR') for r in conditions)
    # This package removes only folders it installed (the app folder).
    for row in table('RemoveFile'):
        assert row['DirProperty'] in ('ApplicationProgramsFolder','INSTALLDIR') and row['FileName']==''
    with tempfile.TemporaryDirectory(prefix='church-show-msi-check-') as tmp:
        subprocess.run([str(tools/'msiextract'),'-C',tmp,str(msi)],check=True,stdout=subprocess.DEVNULL)
        actual={p.name:p for p in Path(tmp).rglob('*') if p.is_file()}
        assert set(actual)==set(record['payload'])
        for file,hash in record['payload'].items():assert digest(actual[file].read_bytes())==hash==digest((payload/file).read_bytes()),file
    data=setup.read_bytes();pe(data);pe((payload/'Church Show.exe').read_bytes())
    assert resource(data,10,101)==msi.read_bytes(),'EXE and MSI do not install the same package'
    assert digest(resource(data,10,102))==record['runtime_bootstrapper_sha256']
    assert b'asInvoker' in resource(data,24,1),'Unexpected administrator manifest'
    for file,hash in record['artifacts'].items():assert digest((out/file).read_bytes())==hash
    record['static_checks_passed']=True
    (out/(name+'-installer-manifest.json')).write_text(json.dumps(record,indent=2)+'\n')
    print('PASS: x64 GUI EXEs; per-user MSI; all payload hashes; shared MSI in Setup.exe; bundled Microsoft runtime; shortcuts; uninstall target; transactional upgrades; downgrade protection; preservation of user files.')
    print('Windows installation/uninstallation has not been executed on this Mac.')
if __name__=='__main__':main()
