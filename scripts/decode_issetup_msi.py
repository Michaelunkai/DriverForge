import sys,zlib,hashlib
d=open(sys.argv[1],'rb').read()
nm=b'AMD_Chipset_Drivers.msi'
start=d.find(nm.decode().encode('utf-16le'))+2*len(nm)
cyc=bytes([0x13,0x35,0x86,0x07]); key=bytes(c^cyc[k%4] for k,c in enumerate(nm)); L=len(key)
z=zlib.decompressobj(); out=bytearray(); p=0; CH=1<<16
while not z.eof:
    chunk=bytearray(d[start+p:start+p+CH])
    if not chunk: break
    for j in range(len(chunk)):
        b=chunk[j]; chunk[j]=(~((((b>>4)|(b<<4))&0xff)^key[((p+j)&0x3ff)%L]))&0xff
    out+=z.decompress(bytes(chunk)); p+=len(chunk)
open(sys.argv[2],'wb').write(out)
print(len(out),hashlib.sha256(out).hexdigest(),out[:4].hex())
