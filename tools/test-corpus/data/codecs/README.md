# Codec fixtures

Reference streams for SigilEdit's display decoders (requirement 8.3). Each
is one frame of 24 × 16 pixels, compressed from a known image, so a
decoder's output can be compared with it. `src/codecs.rs` lists them, with
the image each decodes to and its tolerance.

| Files | Codec | Made by |
| --- | --- | --- |
| `baseline-gray.jpg`, `baseline-rgb.jpg` | JPEG baseline, quality 90 grey and 95 colour (YCbCr, not subsampled) | libjpeg-turbo 2.1.5, through Pillow 10.2 |
| `lossless-12.jpg`, `lossless-16.jpg`, `lossless-rgb.jpg` | JPEG lossless (Process 14): predictor 1 at 12 bits; predictor 7 at 16 bits with a restart every 4 rows; predictor 6, three components | `generate.py`'s own encoder |
| `ls-12.jls`, `ls-rgb.jls`, `ls-near.jls` | JPEG-LS: lossless 12-bit; lossless colour, sample-interleaved; near-lossless (NEAR 2) 8-bit | CharLS 2.4.5, through `jlsenc.cpp` |
| `j2k-16.j2k`, `j2k-rgb.j2k`, `j2k-lossy.j2k` | JPEG 2000 codestreams: reversible 16-bit; reversible colour; irreversible at rate 8 | OpenJPEG 2.5.0, through Pillow 10.2 |
| `rle-16.rle`, `rle-rgb.rle` | RLE Lossless (PS3.5 Annex G), with literal and repeat runs | `generate.py`'s own encoder, its segments checked with Pillow's PackBits decoder |

A `.ref` file holds the 8-bit samples the standard decoder gave for the
lossy stream of the same name: libjpeg-turbo for JPEG, CharLS for JPEG-LS
near-lossless and OpenJPEG for JPEG 2000. The lossless streams decode to
the gradient `src/codecs.rs` computes, which `generate.py` computes the same
way, and each was checked against its encoder's own decoder when it was
made.

They are made once, offline, and checked in; the build never runs the
generator. To make them again, with Python 3, Pillow built with
libjpeg-turbo and OpenJPEG, a C++17 compiler and CharLS 2.4 sources:

```sh
g++ -std=c++17 -DCHARLS_STATIC -I<charls>/include -I<charls>/src jlsenc.cpp <charls>/src/*.cpp -o jlsenc
python3 generate.py . ./jlsenc
```
