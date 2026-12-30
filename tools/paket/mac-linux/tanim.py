import subprocess,re,os,collections,glob,sys
S='/tmp/claude-0/s/932464708704/scratchpad/'; M=S+'macyapi/'; B=S+'art/bak/SliceGame.app/Contents/MacOS/'
L=sorted(glob.glob('/usr/lib/llvm-*/bin'))[-1]+'/'
libs={};syms=collections.defaultdict(set)
for b in ('slicegame','slice-service'):
    out=subprocess.run([L+'llvm-objdump','--macho','--dylibs-used',B+b],capture_output=True,text=True).stdout
    for p,c,v in re.findall(r'\t(\S+) \(compatibility version ([\d.]+), current version ([\d.]+)\)',out):
        libs[p]=(c,v)
    out=subprocess.run([L+'llvm-nm','-m','-u',B+b],capture_output=True,text=True).stdout
    for s,f in re.findall(r'external (\S+) \(from (\S+?)\)',out): syms[f].add(s)
# 0.1.2'de kullanılmayan ama bağlantı satırında istenenler; adları boş, simgeleri açılışta aranır.
F='/System/Library/Frameworks/'
for n in ('IOKit','WebKit','ServiceManagement','AVFoundation','CoreMedia','CoreAudioTypes'):
    libs.setdefault(f'{F}{n}.framework/Versions/A/{n}',('1.0.0','1.0.0'))
for p,(c,v) in libs.items():
    name=os.path.basename(p); short=name.split('.')[0]
    if short=='libSystem': continue
    keys=[k for k in syms if k==short or k==name]
    s=sorted(set().union(*[syms[k] for k in keys])) if keys else []
    out=M+'sdk'+(f'{F}{short}.framework/{short}.tbd' if 'Frameworks' in p else f'/usr/lib/{short}.tbd')
    os.makedirs(os.path.dirname(out),exist_ok=True)
    t=f"--- !tapi-tbd\ntbd-version: 4\ntargets: [ arm64-macos ]\ninstall-name: '{p}'\ncurrent-version: {'.'.join(v.split('.')[:3])}\ncompatibility-version: {c}\n"
    if s: t+="exports:\n  - targets: [ arm64-macos ]\n    symbols: [ "+', '.join("'%s'"%x for x in s)+" ]\n"
    open(out,'w').write(t+'...\n'); print(short,len(s))
print({k:len(v) for k,v in syms.items()})
sysl=open(M+'sdk/usr/lib/libSystem.tbd').read()
print('libSystem eksik:',[x for x in syms.get('libSystem',[]) if x not in sysl][:20])
