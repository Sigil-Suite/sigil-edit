// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

// Encodes a raw image with CharLS, for generate.py. See README.md.
#include <charls/charls.h>
#include <fstream>
#include <iostream>
#include <iterator>
#include <vector>
#include <cstdlib>
// jlsenc <in.raw> <w> <h> <bits> <comps> <ilv:0 none,1 line,2 sample> <near> <out.jls> <decoded.raw>
int main(int argc, char** argv) {
    std::ifstream in(argv[1], std::ios::binary);
    std::vector<uint8_t> src((std::istreambuf_iterator<char>(in)), {});
    charls::frame_info fi{(uint32_t)atoi(argv[2]), (uint32_t)atoi(argv[3]), atoi(argv[4]), atoi(argv[5])};
    charls::jpegls_encoder enc;
    enc.frame_info(fi).interleave_mode((charls::interleave_mode)atoi(argv[6])).near_lossless(atoi(argv[7]));
    std::vector<uint8_t> dst(enc.estimated_destination_size());
    enc.destination(dst);
    size_t n = enc.encode(src);
    dst.resize(n);
    std::ofstream(argv[8], std::ios::binary).write((const char*)dst.data(), dst.size());
    std::vector<uint8_t> dec;
    charls::jpegls_decoder::decode(dst, dec);
    std::ofstream(argv[9], std::ios::binary).write((const char*)dec.data(), dec.size());
    std::cout << n << " bytes; decoded " << dec.size() << "\n";
}
