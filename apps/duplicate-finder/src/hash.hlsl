// A 128-bit fingerprint of every 4 KB block. The same steps as `mix` in hash.rs.
StructuredBuffer<uint> data : register(t0);
RWStructuredBuffer<uint4> prints : register(u0);

uint rotate(uint x, uint n) {
    return (x << n) | (x >> (32 - n));
}

uint finish(uint x) {
    x ^= x >> 16;
    x *= 0x85ebca6b;
    x ^= x >> 13;
    x *= 0xc2b2ae35;
    return x ^ (x >> 16);
}

[numthreads(64, 1, 1)]
void main(uint3 id : SV_DispatchThreadID) {
    uint4 h = uint4(0x9368e53c, 0x2f6af274, 0x586dcd20, 0x8ff7cd62);
    for (uint i = 0; i < 1024; i += 4) {
        uint at = id.x * 1024 + i;
        h.x = rotate(h.x ^ (data[at] * 0x239b961b), 19) + h.y;
        h.y = rotate(h.y ^ (data[at + 1] * 0xab0e9789), 17) + h.z;
        h.z = rotate(h.z ^ (data[at + 2] * 0x38b34ae5), 15) + h.w;
        h.w = rotate(h.w ^ (data[at + 3] * 0xa1e38b93), 13) + h.x;
        h = h * 5 + uint4(0x561ccd1b, 0x0bcaa747, 0x96cd1c35, 0x32ac3b17);
    }
    h = uint4(finish(h.x), finish(h.y), finish(h.z), finish(h.w));
    h.x += h.y + h.z + h.w;
    prints[id.x] = uint4(h.x, h.y + h.x, h.z + h.x, h.w + h.x);
}
