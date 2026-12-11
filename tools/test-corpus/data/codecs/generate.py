# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# Generates the codec fixtures in this folder. See README.md.

import io, struct, subprocess, sys, os
from PIL import Image

OUT = sys.argv[1]
JLS = sys.argv[2]
W, H = 24, 16
TMP = os.environ.get("TMPDIR", "/tmp")

def gradient(x, y, bits):
    a, b, c = {8: (7, 13, 3), 12: (131, 251, 29), 16: (2111, 3907, 257)}[bits]
    if y >= H - 3:
        return (1 << bits) // 3
    return (x * a + y * b + (x ^ y) * c) % (1 << bits)

def smooth(x, y):
    return x * 7 + y * 5

def gray(bits):
    return [gradient(x, y, bits) for y in range(H) for x in range(W)]

def rgb():
    out = []
    for y in range(H):
        for x in range(W):
            out += [gradient(x, y, 8), gradient((x + 5) % W, (y + 3) % H, 8), 255 - gradient(x, y, 8)]
    return out

def write(name, data):
    with open(os.path.join(OUT, name), "wb") as f:
        f.write(bytes(data))
    print(name, len(data))

# ---- JPEG baseline (libjpeg-turbo through Pillow), reference decode by libjpeg-turbo
img = Image.frombytes("L", (W, H), bytes(smooth(x, y) for y in range(H) for x in range(W)))
buf = io.BytesIO(); img.save(buf, "JPEG", quality=90); jpg = buf.getvalue()
write("baseline-gray.jpg", jpg)
write("baseline-gray.ref", Image.open(io.BytesIO(jpg)).tobytes())
img = Image.frombytes("RGB", (W, H), bytes(rgb()))
buf = io.BytesIO(); img.save(buf, "JPEG", quality=95, subsampling=0); jpg = buf.getvalue()
write("baseline-rgb.jpg", jpg)
write("baseline-rgb.ref", Image.open(io.BytesIO(jpg)).convert("RGB").tobytes())

# ---- JPEG 2000 (OpenJPEG through Pillow)
img = Image.frombytes("I;16", (W, H), struct.pack("<%dH" % (W * H), *gray(16)))
buf = io.BytesIO(); img.save(buf, "JPEG2000", no_jp2=True); j2k = buf.getvalue()
write("j2k-16.j2k", j2k)
assert Image.open(io.BytesIO(j2k)).tobytes() == struct.pack("<%dH" % (W * H), *gray(16)), "openjpeg 16 bit round trip"
img = Image.frombytes("RGB", (W, H), bytes(rgb()))
buf = io.BytesIO(); img.save(buf, "JPEG2000", no_jp2=True); j2k = buf.getvalue()
write("j2k-rgb.j2k", j2k)
assert Image.open(io.BytesIO(j2k)).tobytes() == bytes(rgb())
img = Image.frombytes("L", (W, H), bytes(smooth(x, y) for y in range(H) for x in range(W)))
buf = io.BytesIO(); img.save(buf, "JPEG2000", no_jp2=True, irreversible=True, quality_mode="rates", quality_layers=[8]); j2k = buf.getvalue()
write("j2k-lossy.j2k", j2k)
write("j2k-lossy.ref", Image.open(io.BytesIO(j2k)).tobytes())

# ---- JPEG-LS (CharLS)
def charls(name, samples, bits, comps, ilv, near, ref=None):
    raw = os.path.join(TMP, "in.raw"); dec = os.path.join(TMP, "dec.raw")
    data = bytes(samples) if bits <= 8 else struct.pack("<%dH" % len(samples), *samples)
    open(raw, "wb").write(data)
    subprocess.check_call([JLS, raw, str(W), str(H), str(bits), str(comps), str(ilv), str(near), os.path.join(OUT, name), dec])
    decoded = open(dec, "rb").read()
    if near == 0:
        assert decoded == data, name
    if ref:
        write(ref, decoded)
charls("ls-12.jls", gray(12), 12, 1, 0, 0)
charls("ls-rgb.jls", rgb(), 8, 3, 2, 0)
charls("ls-near.jls", [smooth(x, y) for y in range(H) for x in range(W)], 8, 1, 0, 2, "ls-near.ref")

# ---- JPEG lossless, process 14 (written here)
class Bits:
    def __init__(self): self.out = bytearray(); self.acc = 0; self.n = 0
    def put(self, code, length):
        for i in range(length - 1, -1, -1):
            self.acc = (self.acc << 1) | ((code >> i) & 1); self.n += 1
            if self.n == 8:
                self.out.append(self.acc)
                if self.acc == 0xFF: self.out.append(0)
                self.acc = 0; self.n = 0
    def flush(self):
        while self.n: self.put(1, 1)
        return bytes(self.out)

BITS = [0, 1, 5, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 0, 0]
VALS = list(range(17))
def huff_codes():
    codes = {}; code = 0; k = 0
    for length in range(1, 17):
        for _ in range(BITS[length - 1]):
            codes[VALS[k]] = (code, length); code += 1; k += 1
        code <<= 1
    return codes
CODES = huff_codes()

def seg(marker, payload):
    return struct.pack(">HH", marker, len(payload) + 2) + payload

def lossless(samples, precision, predictor, ncomp=1, restart_rows=0, pt=0):
    out = bytearray(b"\xFF\xD8")
    out += seg(0xFFC4, bytes([0x00] + BITS + VALS))
    out += seg(0xFFC3, struct.pack(">BHHB", precision, H, W, ncomp) + b"".join(bytes([c + 1, 0x11, 0]) for c in range(ncomp)))
    if restart_rows:
        out += seg(0xFFDD, struct.pack(">H", restart_rows * W))
    out += seg(0xFFDA, bytes([ncomp]) + b"".join(bytes([c + 1, 0x00]) for c in range(ncomp)) + bytes([predictor, 0, pt]))
    rows = [[[samples[(y * W + x) * ncomp + c] >> pt for x in range(W)] for y in range(H)] for c in range(ncomp)]
    bits = Bits(); rst = 0
    for y in range(H):
        first_line = y == 0 or (restart_rows and y % restart_rows == 0)
        if restart_rows and y and y % restart_rows == 0:
            out += bits.flush(); out += bytes([0xFF, 0xD0 + rst]); rst = (rst + 1) % 8; bits = Bits()
        for x in range(W):
            for c in range(ncomp):
                r = rows[c]
                if first_line and x == 0: p = 1 << (precision - pt - 1)
                elif first_line: p = r[y][x - 1]
                elif x == 0: p = r[y - 1][x]
                else:
                    ra, rb, rc = r[y][x - 1], r[y - 1][x], r[y - 1][x - 1]
                    p = {1: ra, 2: rb, 3: rc, 4: ra + rb - rc, 5: ra + ((rb - rc) >> 1), 6: rb + ((ra - rc) >> 1), 7: (ra + rb) >> 1}[predictor]
                d = (r[y][x] - p) % 65536
                if d >= 32768: d -= 65536
                if d == -32768:
                    code, length = CODES[16]; bits.put(code, length); continue
                ssss = abs(d).bit_length()
                code, length = CODES[ssss]; bits.put(code, length)
                if ssss:
                    bits.put(d if d > 0 else d + (1 << ssss) - 1, ssss)
    out += bits.flush()
    out += b"\xFF\xD9"
    return bytes(out)

write("lossless-12.jpg", lossless(gray(12), 12, 1))
write("lossless-16.jpg", lossless(gray(16), 16, 7, restart_rows=4))
write("lossless-rgb.jpg", lossless(rgb(), 8, 6, ncomp=3))

# ---- RLE Lossless (PS3.5 Annex G), PackBits with replicate runs
def packbits(data):
    out = bytearray(); i = 0
    while i < len(data):
        j = i
        while j < len(data) and j - i < 128 and data[j] == data[i]: j += 1
        if j - i >= 3:
            out += bytes([(257 - (j - i)) & 0xFF, data[i]]); i = j; continue
        j = i
        while j < len(data) and j - i < 128 and not (j + 2 < len(data) and data[j] == data[j + 1] == data[j + 2]): j += 1
        out += bytes([j - i - 1]) + bytes(data[i:j]); i = j
    if len(out) % 2: out.append(0x80)  # a no-op byte (-128) pads the segment
    return bytes(out)

def check_packbits(segment, expected):
    got = Image.frombytes("L", (len(expected), 1), segment, "packbits", "L").tobytes()
    assert got == bytes(expected), "packbits"

def rle(planes):
    segs = [packbits(p) for p in planes]
    for s, p in zip(segs, planes): check_packbits(s, p)
    header = [len(segs)] + [0] * 15; at = 64
    for k, s in enumerate(segs): header[k + 1] = at; at += len(s)
    return struct.pack("<16I", *header) + b"".join(segs)

g = gray(16)
write("rle-16.rle", rle([[v >> 8 for v in g], [v & 0xFF for v in g]]))
c = rgb()
write("rle-rgb.rle", rle([c[0::3], c[1::3], c[2::3]]))
