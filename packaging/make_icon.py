"""Wrap the actual tray glyph in an ICO for Windows Setup. No third-party art."""
from pathlib import Path
import re
import struct

base = Path(__file__).resolve().parent
source = (base.parent/'src/platform/windows/tray.rs').read_text(encoding='utf-8')
rows = re.findall(r'b"([#o.]{16})"', source)
if len(rows) != 16:
    raise ValueError('Unexpected tray glyph')
side = 32
pixels, mask = bytearray(), bytearray()
for y in reversed(range(side)):
    row = 0
    for x in range(side):
        token = rows[y//2][x//2]
        pixels += struct.pack('<I', {'#':0xff263145,'o':0xffffc64d,'.':0}[token])
        if token == '.': row |= 1 << (31-x)
    mask += row.to_bytes(4,'big')
image = struct.pack('<IiiHH6I',40,side,2*side,1,32,0,0,0,0,0,0)+pixels+mask
output = base/'assets'/'Highlight.ico';output.parent.mkdir(exist_ok=True)
output.write_bytes(struct.pack('<HHHBBBBHHII',0,1,1,side,side,0,0,1,32,len(image),22)+image)
# PNG scanlines have top-down RGBA samples and a leading filter byte.
import zlib
palette = {'#':bytes.fromhex('263145ff'),'o':bytes.fromhex('ffc64dff'),'.':bytes(4)}
def chunk(tag, data):
    return struct.pack('>I',len(data))+tag+data+struct.pack('>I',zlib.crc32(tag+data))
scan=b''.join(b'\0'+b''.join(palette[rows[y//2][x//2]] for x in range(side)) for y in range(side))
output.with_suffix('.png').write_bytes(b'\x89PNG\r\n\x1a\n'+chunk(b'IHDR',struct.pack('>IIBBBBB',side,side,8,6,0,0,0))+chunk(b'IDAT',zlib.compress(scan))+chunk(b'IEND',b''))
