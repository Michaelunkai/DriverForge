"""Static trace (never executes the exe): find callers of ReadFile/SetFilePointer/ReadFileEx in AMD_Chipset_Drivers.exe
near the 'ISSetupStream' string ref, then list tight loops with xor/rol/ror/add on bytes (candidate byte-transform).
usage: python trace_issetup_reader.py AMD_Chipset_Drivers.exe  (needs pefile+capstone)"""
import sys,struct,pefile
from capstone import *
f=sys.argv[1]; pe=pefile.PE(f); d=open(f,'rb').read()
base=pe.OPTIONAL_HEADER.ImageBase; is64=pe.FILE_HEADER.Machine==0x8664
tx=[s for s in pe.sections if s.Name.startswith(b'.text')][0]
code=d[tx.PointerToRawData:tx.PointerToRawData+tx.SizeOfRawData]; tva=tx.VirtualAddress
md=Cs(CS_ARCH_X86,CS_MODE_64 if is64 else CS_MODE_32)
iat={}
for e in pe.DIRECTORY_ENTRY_IMPORT:
    for i in e.imports:
        if i.name and i.name.decode() in ('ReadFile','SetFilePointer','SetFilePointerEx','CreateFileMappingW','MapViewOfFile','ReadFileEx'):
            iat[i.address if not is64 else i.address]=i.name.decode()
print('machine',hex(pe.FILE_HEADER.Machine),'base',hex(base),'IAT',{hex(k):v for k,v in iat.items()})
sref=d.find(b'ISSetupStream\0')
print('string raw',hex(sref))
ins=list(md.disasm(code,base+tva))
print('instructions',len(ins))
calls=[]
for x in ins:
    if x.mnemonic=='call':
        for k,v in iat.items():
            if hex(k) in x.op_str: calls.append((x.address,v))
print('IO call sites',len(calls))
focus=0x4405c4
near=[(a,v) for a,v in calls if abs(a-focus)<0x3000]
print('IO calls within 0x3000 of ISSetupStream arg-type check %#x:'%focus)
for a,v in near: print(' ',hex(a),v)
# candidate loops: backward jcc whose body (<=64 bytes) has byte xor/rol/ror/add/sub on 8-bit regs or mem
cand=[]
for n,x in enumerate(ins):
    if x.mnemonic.startswith('j') and x.mnemonic!='jmp' and x.op_str.startswith('0x'):
        t=int(x.op_str,16)
        if base+tva<=t<x.address and x.address-t<=64:
            body=[y for y in ins if t<=y.address<=x.address]
            ops=[y.mnemonic for y in body]
            if any(m in ops for m in('xor','rol','ror')) and any('byte ptr' in y.op_str for y in body):
                cand.append((t,x.address,body))
print('candidate byte-transform loops',len(cand))
for t,e,body in cand:
    flag='  <== NEAR READER' if abs(t-focus)<0x6000 else ''
    print('loop',hex(t),'-',hex(e),flag)
    if flag:
        for y in body: print('   ',hex(y.address),y.mnemonic,y.op_str)
