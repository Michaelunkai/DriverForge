"""Print offsets of the ISSetupStream cipher constant (key xor cycle 13 35 86 07) in the inner AMD exe."""
import sys,re
d=open(sys.argv[1],'rb').read()
for m in re.finditer(rb'\x81.{1,2}\x13\x35\x86\x07|\x13\x35\x86\x07',d[:0x100000]):
    print('cipher constant 0x07863513 at raw',hex(m.start()),d[m.start():m.start()+8].hex(' '))
print('ISSetupStream ascii at',[hex(m.start()) for m in re.finditer(rb'ISSetupStream',d)][:3])
