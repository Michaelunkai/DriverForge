"""Static scan of AMD_Chipset_Drivers.exe (InstallShield) for the ISSetupStream cipher. Never executes the exe.
usage: python scan_issetup_cipher.py AMD_Chipset_Drivers.exe"""
import sys,struct,re
d=open(sys.argv[1],'rb').read()
print('size',len(d))
sig={'AES-Sbox':bytes.fromhex('637c777bf26b6fc53001672bfed7ab76'),'AES-InvSbox':bytes.fromhex('52096ad53036a538bf40a39e81f3d7fb'),
'AES-Te0':struct.pack('<I',0xc66363a5),'Blowfish-P':struct.pack('<I',0x243f6a88),'SHA256-K':struct.pack('<I',0x428a2f98),
'MD5-T':struct.pack('<I',0xd76aa478),'SHA1-init':struct.pack('<I',0x67452301),'DES-sbox':bytes.fromhex('0e040d010208030a'),
'CRC32-poly':struct.pack('<I',0x77073096),'AES-NI aesdec':b'\x66\x0f\x38\xde','AES-NI aesenc':b'\x66\x0f\x38\xdc',
'str ISSetupStream (ascii)':b'ISSetupStream','str InstallShield':b'InstallShield\0','str CryptCreateHash':b'CryptCreateHash'}
for k,v in sig.items():
    offs=[hex(m.start()) for m in re.finditer(re.escape(v),d)][:6]
    print(f'{k:28}',offs or 'NOT FOUND')
o=d.find(b'ISSetupStream\0\x03\x00')
print('overlay stream header at',hex(o))
for m in re.finditer(rb'(?:[\x20-\x7e]\x00){5,}',d[o:o+30_000_000]):
    s=m.group().decode('utf-16le')
    if '.' in s: print('entry name',hex(o+m.start()),s[:60])
