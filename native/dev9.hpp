#pragma once

// Fork (online): a virtual PS2 Network Adaptor (DEV9 expansion bay + SPEED + SMAP Ethernet), so the game's own Sony
// network modules (DEV9, SMAP, INET, ...) that the IOP already interprets find an adaptor. Ethernet frames travel between
// PCs as UDP datagrams (port GT4_NET_PORT, 31800 by default): to the local network's broadcast address and to the peers in
// GT4_NET_PEERS (host[:port] list, for PCs on another network such as a Tailscale tailnet). Written from the ps2sdk
// register headers. The adaptor exists only with GT4_NET=1 (the launcher's LAN switch) or a named peer.

#include <cstdint>

namespace gt4::dev9 {

// True when the LAN is on (GT4_NET=1 or GT4_NET_PEER(S) set); off, the game sees no adaptor at all.
bool enabled();

// IOP physical addresses this device answers: the DEV9 registers (0x1F801460..0x1F80147F) and the SPEED/SMAP window
// (0x10000000..0x1000FFFF).
bool owns(std::uint32_t physical);
std::uint32_t read(std::uint32_t physical, unsigned size);
void write(std::uint32_t physical, std::uint32_t value, unsigned size);
// DEV9 DMA (IOP channel 8): words between IOP RAM and the SMAP FIFO that has DMA enabled.
void dma(std::uint32_t madr, std::uint32_t words, bool to_device);
void reset();

}
