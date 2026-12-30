import subprocess,re,glob,sys
S='/tmp/claude-0/s/932464708704/scratchpad/'; R=S+'macyapi/target/aarch64-apple-darwin/release/'; B=S+'art/bak/SliceGame.app/Contents/MacOS/'
L=sorted(glob.glob('/usr/lib/llvm-*/bin'))[-1]+'/'
def run(*a): return subprocess.run([L+a[0],*a[1:]],capture_output=True,text=True).stdout
for b in ('slicegame','slice-service'):
    try: open(R+b,'rb')
    except OSError: print(b,'yok'); continue
    print('==',b,subprocess.run(['file','-b',R+b],capture_output=True,text=True).stdout[:90])
    f=lambda p:dict(re.findall(r'external (\S+) \((?:from )?([^)]*)\)',run('llvm-nm','-m','-u',p)))
    n,o=f(R+b),f(B+b)
    print('toplam',len(n),'eski',len(o))
    flat={s:w for s,w in n.items() if 'dynamically' in w or 'flat' in w}
    print('açılışta aranacak:',flat)
    print('yeri farklı:',{s:(o[s],n[s]) for s in n if s in o and o[s]!=n[s] and s not in flat})
    print('yeni:',{s:w for s,w in n.items() if s not in o and s not in flat})
    d=lambda p:set(re.findall(r'\t(\S+) \(compat',run('llvm-objdump','--macho','--dylibs-used',p)))
    print('fazla kütüphane',d(R+b)-d(B+b),'eksik',d(B+b)-d(R+b))
    h=run('llvm-objdump','--macho','--private-headers',R+b)
    print(re.findall(r'minos \S+|sdk \S+',h),'imza' if 'LC_CODE_SIGNATURE' in h else 'imza yok')
