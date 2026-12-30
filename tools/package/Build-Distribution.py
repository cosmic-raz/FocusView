"""Offline, explicit-input package builder. Never reads profiles or media.

Requires an exact successful gate and source snapshot. Dirty-source output is
explicitly marked as a development candidate and never called a final release.
"""
import argparse, hashlib, json, pathlib, shutil, subprocess, tomllib, zipfile

def read(p): return json.loads(p.read_text(encoding='utf-8-sig'))
def sha(p):
    h=hashlib.sha256()
    with p.open('rb') as f:
        for block in iter(lambda:f.read(1024*1024),b''):h.update(block)
    return h.hexdigest()
def encoded(value):return (json.dumps(value,ensure_ascii=True,sort_keys=True,indent=2)+'\n').encode('utf8')
def safe_name(name):
    assert name and len(name)<=220 and '\\' not in name and not name.startswith('/')
    for part in name.split('/'):
        assert part and len(part)<=128 and part not in ('.','..') and not part.endswith(('.', ' '))
        assert all(c.isascii() and (c.isalnum() or c in '._-+ ') for c in part)
        stem=part.split('.')[0].upper()
        assert stem not in ('CON','PRN','AUX','NUL')
        assert not (len(stem)==4 and stem[:3] in ('COM','LPT') and stem[-1] in '123456789')
    return name
def ordinary(path):
    assert path.is_file() and not path.is_symlink()
    assert not getattr(path.stat(follow_symlinks=False),'st_file_attributes',0)&0x400
    for parent in path.parents:
        assert not parent.is_symlink() and not getattr(parent.stat(follow_symlinks=False),'st_file_attributes',0)&0x400
    return path
def closure(metadata):
    packages={p['id']:p for p in metadata['packages']}
    nodes={n['id']:n for n in metadata['resolve']['nodes']}
    roots=[p['id'] for p in packages.values() if p['name'] in ('focusview-rust','focusview-filmstrip-component','focusview-installer') and p['source'] is None]
    assert len(roots)==3
    seen=set();pending=roots[:]
    while pending:
        current=pending.pop()
        if current in seen:continue
        seen.add(current)
        for dep in nodes[current]['deps']:
            if any(k['kind'] in (None,'build') for k in dep['dep_kinds']):pending.append(dep['pkg'])
    return [packages[p] for p in sorted(seen)]
FIRST_PARTY_LICENSE='GPL-3.0-only'
GATE_ARTIFACTS=(
    ('focusview-rust.exe','executable_sha256'),
    ('focusview_filmstrip_component.dll','filmstrip_component_sha256'),
    ('focusview-setup.exe','installer_sha256'),
)
def verify_gate_artifacts(inputs,report):
    assert set(inputs)=={name for name,_ in GATE_ARTIFACTS},'Unexpected distribution artifact set'
    for name,key in GATE_ARTIFACTS:
        expected=report.get(key)
        assert isinstance(expected,str) and len(expected)==64,f'Missing or invalid {key} in gate report'
        assert sha(inputs[name]).lower()==expected.lower(),f'{name} SHA-256 differs from gate {key}'
def adaptations(production_names,sources,notice_files):
    """Fail closed if a linked adaptation's reviewed notice is absent or changed."""
    if 'focusview-collation' not in production_names:return []
    source='third_party/dotnet-runtime8-collation-LICENSE.txt'
    destination='licenses/project-adaptations-and-optional-notices/dotnet-runtime8-collation-LICENSE.txt'
    reviewed='cbff440b0d8166de75b5dae0e18498c869b3521974b37df7c7093a349e560b3a'
    assert sources.get(source,'').lower()==reviewed,'Collation adaptation notice is not the reviewed source'
    assert notice_files.get(destination,{}).get('sha256','').lower()==reviewed,'Collation adaptation notice missing from reviewed distribution inventory'
    return [{'name':'dotnet-runtime8-collation','license':'MIT','revision':'a83db3e0eb2defb6220e15dae2f1a0462fdbf99f','notice':destination,'sha256':reviewed}]
def main():
    parser=argparse.ArgumentParser(description=__doc__)
    for key in ('repo','gate','frozen','metadata','notices','runtime','runtime_proof','output'):
        parser.add_argument('--'+key.replace('_','-'),required=True,type=pathlib.Path)
    parser.add_argument('--target-dir', type=pathlib.Path,
                        help='Cargo target directory used by the verification gate')
    parser.add_argument('--allow-dirty-candidate',action='store_true')
    args=parser.parse_args();repo=args.repo.resolve();out=args.output.resolve()
    assert not out.exists(),'Output must be new; no package is overwritten.'
    assert repo not in out.parents or 'artifacts' in out.relative_to(repo).parts
    head=subprocess.check_output(['git','rev-parse','HEAD'],cwd=repo,text=True).strip()
    dirty=bool(subprocess.check_output(['git','status','--porcelain','--untracked-files=normal'],cwd=repo))
    assert not dirty or args.allow_dirty_candidate,'Release distributions require a clean source commit.'
    report=read(args.gate);frozen=read(args.frozen)
    assert report['status']=='success' and report['tests_failed']==0 and report['commit']==head==frozen['head']
    assert all(c['exit_code']==0 for c in report['checks']) and {c['name'] for c in report['checks']}=={'format','tests','clippy','release'}
    sources=frozen['sources'];assert all(sha(ordinary(repo/name)).lower()==digest.lower() for name,digest in sources.items())
    assert 'crates/focusview-installer/src/transaction.rs' in sources
    source_tree=hashlib.sha256(encoded({p:h.lower() for p,h in sources.items()})).hexdigest()
    target_dir = (repo / (args.target_dir or 'target')).resolve()
    recorded_target = report.get('cargo_target_directory')
    if recorded_target is not None:
        assert target_dir == pathlib.Path(recorded_target).resolve(), 'Cargo target directory differs from the gate'
    inputs={name:ordinary(target_dir/'release'/name) for name,_ in GATE_ARTIFACTS}
    verify_gate_artifacts(inputs,report)
    runtime=ordinary(args.runtime.resolve());proof=read(args.runtime_proof)
    assert sha(runtime).lower()==proof['sha256'].lower() and runtime.stat().st_size==proof['bytes'] and proof['signature_status']=='Valid' and proof['copy_is_byte_identical']
    version=tomllib.loads((repo/'Cargo.toml').read_text(encoding='utf-8-sig'))['package']['version']
    if dirty:version+='-candidate.'+source_tree[:12]
    metadata=read(args.metadata);production=closure(metadata)
    production_keys={(p['name'],p['version']) for p in production if p['source'] is not None or p['name'] in ('turbojpeg-sys','eframe')}
    notice_root=args.notices.resolve();notices=read(notice_root/'notice-manifest.json')
    reviewed={(p['name'],p['version']) for p in notices['packages']}
    assert production_keys<=reviewed,('Unreviewed production dependency notices',production_keys-reviewed)
    portable=[]
    for p in notices['packages']:
        entry={k:p[k] for k in ('name','version','declared_license','selected_license','repository','notices') if k in p}
        entry['in_production_normal_or_build_closure']=(p['name'],p['version']) in production_keys
        portable.append(entry)
    # Only files in the reviewed inventory are admitted. Never copy a whole
    # cache/artifact directory or the private audit manifests themselves.
    notice_files={safe_name(f['path']):f for f in notices['files']}
    assert len(notice_files)==len(notices['files'])
    linked_adaptations=adaptations({p['name'] for p in production},sources,notice_files)
    for name,f in notice_files.items():
        p=ordinary(notice_root/name);assert p.stat().st_size==f['bytes'] and sha(p).lower()==f['sha256'].lower()
    out.mkdir(parents=True);payload=out/'payload';payload.mkdir()
    for name,path in inputs.items():
        destination=out/name if name=='focusview-setup.exe' else payload/name
        shutil.copy2(path,destination)
    shutil.copy2(runtime,payload/'vcruntime140.dll');shutil.copy2(runtime,out/'vcruntime140.dll')
    for name in sorted(notice_files):
        dest=payload/name;dest.parent.mkdir(parents=True,exist_ok=True);shutil.copy2(notice_root/name,dest)
    third_party={'schema':1,'scope':'Windows normal/build dependency inventory plus retained font/native/adaptation notices; inclusion is not a linked-code assertion.','packages':sorted(portable,key=lambda p:(p['name'],p['version'])),'supplemental_fonts':notices['supplemental_fonts'],'mpl_source':notices['mpl_source'],'runtime':{k:proof[k] for k in ('name','bytes','file_version','sha256','documentation')},'first_party_license':FIRST_PARTY_LICENSE}
    third_party['adaptations']=linked_adaptations
    (payload/'third-party.json').write_bytes(encoded(third_party))
    build={'schema':1,'application':'FocusView.Rust.Independent','version':version,'source_commit':head,'source_tree_sha256':source_tree,'dirty_candidate':dirty,'target':'x86_64-pc-windows-msvc','cargo_lock_sha256':sha(repo/'Cargo.lock'),'production_normal_and_build_packages':[{'name':p['name'],'version':p['version']} for p in sorted(production,key=lambda p:(p['name'],p['version']))],'source_files':{p:h.lower() for p,h in sources.items()},'inputs':{name:{'bytes':p.stat().st_size,'sha256':sha(p)} for name,p in inputs.items()}}
    (payload/'build-info.json').write_bytes(encoded(build))
    (out/'README.txt').write_text('FocusView Rust — independent per-user package\n\nRun focusview-setup.exe install to install in your LOCALAPPDATA/Programs/FocusView Rust directory.\nUse update, rollback, verify, recover or uninstall for an existing installation.\nAn explicit --root ABSOLUTE_PATH selects a separate destination.\nThe viewer is current/focusview-rust.exe under the installation root.\nNo file associations, administrator runtime installation, photo uploads or C# profile migration are performed.\nKeep this package for repair or reinstall. Settings and optional models use their separate Rust locations and are not removed by uninstall.\n'+('This is an uncommitted development candidate, not the completed release.\n' if dirty else ''),encoding='utf8',newline='\n')
    files=[];seen=set()
    for p in sorted(payload.rglob('*')):
        if p.is_dir():continue
        name=safe_name(p.relative_to(payload).as_posix());key=name.lower();assert key not in seen;seen.add(key)
        files.append({'path':name,'bytes':p.stat().st_size,'sha256':sha(p)})
    manifest={'schema':1,'application':'FocusView.Rust.Independent','version':version,'source_commit':head,'architecture':'windows-x86_64','files':files}
    (payload/'package.json').write_bytes(encoded(manifest))
    # Installer validation is a required independent readback of the artifact.
    subprocess.run([str(out/'focusview-setup.exe'),'verify','--package',str(payload)],check=True,cwd=out)
    archive=out.with_suffix('.zip');assert not archive.exists()
    with zipfile.ZipFile(archive,'w',compression=zipfile.ZIP_DEFLATED,compresslevel=9,strict_timestamps=True) as z:
        for p in sorted(out.rglob('*')):
            if not p.is_file():continue
            name=safe_name(p.relative_to(out).as_posix());info=zipfile.ZipInfo(name,date_time=(1980,1,1,0,0,0));info.create_system=0;info.external_attr=0x20;info.compress_type=zipfile.ZIP_DEFLATED
            with z.open(info,'w',force_zip64=True) as dest,p.open('rb') as source:shutil.copyfileobj(source,dest,1024*1024)
    receipt={'version':version,'source_commit':head,'source_tree_sha256':source_tree,'dirty_candidate':dirty,'files':len(files),'payload_bytes':sum(f['bytes'] for f in files),'archive_bytes':archive.stat().st_size,'archive_sha256':sha(archive),'package_manifest_sha256':sha(payload/'package.json'),'scope':'Reproducible artifact construction; native viewer/installer/update/rollback acceptance is separate.'}
    out.with_suffix('.receipt.json').write_bytes(encoded(receipt));print(json.dumps(receipt))
if __name__=='__main__':main()
