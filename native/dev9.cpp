// Fork (online): virtual PS2 Network Adaptor. See dev9.hpp. Register layout from the ps2sdk headers dev9regs.h,
// speedregs.h and smapregs.h (AFL 2.0); behaviour written here from those headers and the ps2sdk dev9/smap drivers.

#include "dev9.hpp"


#include "hw.hpp"
#include "iop.hpp"
#include "kernel.hpp"
#include "ps2/system.hpp"

#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#include <winsock2.h>
#include <ws2tcpip.h>

#include <algorithm>
#include <array>
#include <cstdarg>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <deque>
#include <string>
#include <vector>

namespace ps2 {
extern std::uint8_t g_ram[];  // EE main memory (ps2/memory.hpp)
}

namespace gt4::dev9 {

namespace {

namespace iop = ps2::iop;

constexpr unsigned kDev9Irq = 13;

// DEV9 (CXD9611 expansion bay) registers, 16-bit, at 0x1F801460.
constexpr std::uint32_t kDev9Base = 0x1F801460u;
constexpr std::uint32_t kDev9End = 0x1F801480u;
// SPEED registers at IOP 0xB0000000 (physical 0x10000000); SMAP registers at +0x100.
constexpr std::uint32_t kSpeedBase = 0x10000000u;
constexpr std::uint32_t kSpeedEnd = 0x10010000u;

constexpr std::uint32_t kSpdRev = 0x00, kSpdRev1 = 0x02, kSpdRev3 = 0x04, kSpdRev8 = 0x0e;
constexpr std::uint32_t kSpdDmaCtrl = 0x24, kSpdIntrStat = 0x28, kSpdIntrMask = 0x2a;
constexpr std::uint32_t kSpdPioDir = 0x2c, kSpdPioData = 0x2e;
constexpr std::uint16_t kSpdRevision = 0x11; // ES2
constexpr std::uint16_t kSpdCapsSmap = 0x01;

// SMAP registers as SPEED offsets (SMAP base 0x100).
constexpr std::uint32_t kSmapBdMode = 0x102, kSmapIntrClr = 0x128;
constexpr std::uint32_t kTxFifoCtrl = 0x1000, kTxFifoWrPtr = 0x1004, kTxFifoSize = 0x1008, kTxFifoFrameCnt = 0x100C,
                        kTxFifoFrameInc = 0x1010, kTxFifoData = 0x1100;
constexpr std::uint32_t kRxFifoCtrl = 0x1030, kRxFifoRdPtr = 0x1034, kRxFifoSize = 0x1038, kRxFifoFrameCnt = 0x103C,
                        kRxFifoFrameDec = 0x1040, kRxFifoData = 0x1200;
constexpr std::uint32_t kEmac3Base = 0x2000, kEmac3End = 0x2100;
constexpr std::uint32_t kTxBdBase = 0x3000, kRxBdBase = 0x3200, kBdEnd = 0x3400;
constexpr unsigned kBdCount = 64;

constexpr std::uint8_t kFifoReset = 0x01, kFifoDmaEnable = 0x02;
constexpr std::uint16_t kIntrEmac3 = 1u << 6, kIntrRxEnd = 1u << 5, kIntrTxEnd = 1u << 4, kIntrRxDnv = 1u << 3,
                        kIntrTxDnv = 1u << 2;
constexpr std::uint16_t kBdTxReady = 1u << 15, kBdRxEmpty = 1u << 15;

constexpr std::uint32_t kTxBufferSize = 4096, kRxBufferSize = 16384;
constexpr std::uint32_t kTxBufferBase = 0x1000, kRxBufferBase = 0x4000;

// EMAC3 registers (32-bit logical values; the bus sees two 16-bit halves, high half first).
constexpr std::uint32_t kE3Mode0 = 0x00, kE3Mode1 = 0x04, kE3TxMode0 = 0x08, kE3IntrStat = 0x14, kE3IntrEnable = 0x18,
                        kE3StaCtrl = 0x5C;
constexpr std::uint32_t kE3SoftReset = 1u << 29, kE3RxIdle = 1u << 31, kE3TxIdle = 1u << 30;
constexpr std::uint32_t kE3TxGnp0 = 1u << 31, kE3TxGnp1 = 1u << 30;
constexpr std::uint32_t kE3InternalLoopback = 1u << 30;
constexpr std::uint32_t kPhyOpComplete = 1u << 15, kPhyRead = 1u << 12, kPhyWrite = 2u << 12;

// DP83846A PHY registers.
constexpr std::uint16_t kBmcrReset = 1u << 15, kBmcrLoopback = 1u << 14;

struct Bd {
    std::uint16_t ctrl_stat, reserved, length, pointer;
};

struct State {
    std::array<std::uint16_t, 16> dev9{};
    std::array<std::uint16_t, 0x80> spd{}; // SPEED registers 0x00..0xFF (16-bit cells)
    std::uint16_t intr_stat = 0;
    std::uint8_t bd_mode = 0;
    std::uint8_t tx_ctrl = 0, rx_ctrl = 0;
    std::uint32_t tx_wr = 0, rx_rd = 0, rx_wr = 0;
    std::uint16_t tx_size = 0, rx_size = 0;
    std::uint8_t tx_frames = 0, rx_frames = 0;
    unsigned tx_index = 0, rx_index = 0;
    std::array<std::uint8_t, kTxBufferSize> tx_buffer{};
    std::array<std::uint8_t, kRxBufferSize> rx_buffer{};
    std::array<std::uint8_t, kBdCount * 8> tx_bd{}, rx_bd{};
    std::array<std::uint16_t, 0x80> emac3{}; // 16-bit cells of EMAC3 0x00..0xFF
    std::array<std::uint16_t, 32> phy{};
    // Serial EEPROM (93C46-like) on the SPEED PIO pins.
    std::uint8_t pio_dir = 0, pio_out = 0;
    bool ee_clock = false, ee_reading = false, ee_bit_out = false;
    unsigned ee_bits = 0, ee_read_bit = 0;
    std::uint32_t ee_command = 0;
};

State g;
std::array<std::uint16_t, 4> g_eeprom{};
std::array<std::uint8_t, 6> g_mac{};
bool g_logged_start = false;

// UDP transport: a small virtual switch. Each other PC is a peer (an IPv4 address and UDP port). Frames to a MAC
// address already seen go to the peer it came from; broadcasts and unknown addresses go to every peer, and to the
// local network's broadcast address so PCs on the same network find each other without any address typed in.
struct Peer {
    sockaddr_in address{};
    bool named = false;  // given in GT4_NET_PEER(S): always sent to, accepted even from a public address
    bool heard = false;  // a frame has arrived from it
};
struct LearnedMac {
    std::array<std::uint8_t, 6> mac{};
    std::size_t peer = 0;
};
SOCKET g_socket = INVALID_SOCKET;
unsigned short g_port = 31800;
std::vector<Peer> g_peers;
std::vector<LearnedMac> g_learned_macs;
bool g_lan_broadcast = true;
bool g_poll_scheduled = false;
std::uint64_t g_sent = 0, g_received = 0;

void log(const char *format, ...) {
    va_list args;
    va_start(args, format);
    std::fputs("[net] ", stderr);
    std::vfprintf(stderr, format, args);
    std::fputc('\n', stderr);
    va_end(args);
}

std::uint16_t swap16(std::uint16_t v) { return static_cast<std::uint16_t>((v >> 8) | (v << 8)); }

// ---- MAC address and EEPROM ----

void make_mac() {
    // 00:04:1F is Sony's OUI (the real adaptors' prefix). The rest comes from GT4_NET_MAC or the computer name, so two
    // PCs get different addresses.
    g_mac = {0x00, 0x04, 0x1F, 0x00, 0x00, 0x00};
    unsigned parsed[6];
    const char *env = std::getenv("GT4_NET_MAC");
    if (env && std::sscanf(env, "%x:%x:%x:%x:%x:%x", &parsed[0], &parsed[1], &parsed[2], &parsed[3], &parsed[4],
                           &parsed[5]) == 6) {
        for (int i = 0; i < 6; ++i) g_mac[i] = static_cast<std::uint8_t>(parsed[i]);
    } else {
        char name[256] = {};
        DWORD size = sizeof name;
        GetComputerNameA(name, &size);
        std::uint32_t hash = 2166136261u; // FNV-1a
        for (DWORD i = 0; i < size; ++i) hash = (hash ^ static_cast<std::uint8_t>(name[i])) * 16777619u;
        g_mac[3] = static_cast<std::uint8_t>(hash >> 16);
        g_mac[4] = static_cast<std::uint8_t>(hash >> 8);
        g_mac[5] = static_cast<std::uint8_t>(hash);
    }
    for (int i = 0; i < 3; ++i) g_eeprom[i] = static_cast<std::uint16_t>(g_mac[i * 2] | (g_mac[i * 2 + 1] << 8));
    g_eeprom[3] = static_cast<std::uint16_t>(g_eeprom[0] + g_eeprom[1] + g_eeprom[2]);
}

void eeprom_pins(std::uint8_t value) {
    const bool select = value & 0x80, clock = value & 0x40, data_in = value & 0x20;
    if (!select) {
        g.ee_bits = 0;
        g.ee_command = 0;
        g.ee_reading = false;
        g.ee_bit_out = false;
        g.ee_clock = clock;
        return;
    }
    if (clock && !g.ee_clock) {
        if (!g.ee_reading) {
            // Start bit, 2 opcode bits, 6 address bits; a read (opcode 10) then outputs a dummy 0.
            if (g.ee_bits == 0 && !data_in) {
                // waiting for the start bit
            } else {
                g.ee_command = (g.ee_command << 1) | (data_in ? 1u : 0u);
                ++g.ee_bits;
                if (g.ee_bits == 9) {
                    const std::uint32_t opcode = (g.ee_command >> 6) & 3u;
                    if (opcode == 2u) {
                        g.ee_reading = true;
                        g.ee_read_bit = (g.ee_command & 0x3Fu) * 16u;
                        g.ee_bit_out = false;
                    }
                }
            }
        } else {
            const unsigned word = (g.ee_read_bit / 16u) & 63u, bit = 15u - g.ee_read_bit % 16u;
            const std::uint16_t data = word < g_eeprom.size() ? g_eeprom[word] : 0;
            g.ee_bit_out = (data >> bit) & 1u;
            ++g.ee_read_bit;
        }
    }
    g.ee_clock = clock;
}

// ---- interrupts ----

std::uint16_t spd_intr_stat() {
    std::uint16_t stat = g.intr_stat;
    const std::uint32_t e3_stat = (std::uint32_t{g.emac3[kE3IntrStat / 2]} << 16) | g.emac3[kE3IntrStat / 2 + 1];
    const std::uint32_t e3_enable = (std::uint32_t{g.emac3[kE3IntrEnable / 2]} << 16) | g.emac3[kE3IntrEnable / 2 + 1];
    if (e3_stat & e3_enable) stat |= kIntrEmac3;
    return stat;
}

void update_irq() {
    if (spd_intr_stat() & g.spd[kSpdIntrMask / 2]) iop::hw::raise_interrupt(kDev9Irq);
}

void raise(std::uint16_t bits) {
    g.intr_stat |= bits;
    update_irq();
}

// ---- buffer descriptors ----

Bd bd_at(std::array<std::uint8_t, kBdCount * 8> &table, unsigned index) {
    Bd bd;
    std::memcpy(&bd, table.data() + (index % kBdCount) * 8, 8);
    if (g.bd_mode & 1u) {
        bd.ctrl_stat = swap16(bd.ctrl_stat);
        bd.length = swap16(bd.length);
        bd.pointer = swap16(bd.pointer);
    }
    return bd;
}

void set_bd(std::array<std::uint8_t, kBdCount * 8> &table, unsigned index, Bd bd) {
    if (g.bd_mode & 1u) {
        bd.ctrl_stat = swap16(bd.ctrl_stat);
        bd.length = swap16(bd.length);
        bd.pointer = swap16(bd.pointer);
    }
    std::memcpy(table.data() + (index % kBdCount) * 8, &bd, 8);
}

// ---- receive ----

bool loopback() {
    const std::uint32_t mode1 = (std::uint32_t{g.emac3[kE3Mode1 / 2]} << 16) | g.emac3[kE3Mode1 / 2 + 1];
    return (g.phy[0] & kBmcrLoopback) || (mode1 & kE3InternalLoopback);
}

void receive(const std::uint8_t *frame, std::uint32_t length) {
    if (length < 60) length = 60; // short frames arrive padded, as on the wire
    Bd bd = bd_at(g.rx_bd, g.rx_index);
    if (!(bd.ctrl_stat & kBdRxEmpty)) {
        static unsigned dropped = 0;
        if (++dropped <= 20 || dropped % 1000 == 0) log("receive descriptors full: frame of %u bytes dropped (%u so far)", length, dropped);
        raise(kIntrRxDnv);
        return;
    }
    const std::uint32_t start = g.rx_wr;
    for (std::uint32_t i = 0; i < length; ++i) g.rx_buffer[(start + i) % kRxBufferSize] = i < 1600 ? frame[i] : 0;
    g.rx_wr = (start + ((length + 3u) & ~3u)) % kRxBufferSize;
    bd.ctrl_stat = 0;
    bd.length = static_cast<std::uint16_t>(length);
    bd.pointer = static_cast<std::uint16_t>(kRxBufferBase + start);
    set_bd(g.rx_bd, g.rx_index, bd);
    g.rx_index = (g.rx_index + 1) % kBdCount;
    ++g.rx_frames;
    raise(kIntrRxEnd);
}

// ---- built-in DHCP server ----
// A network configuration with "Use DHCP" would wait for a server forever on a LAN made of two virtual adaptors, so
// the adaptor answers its own console's DHCP requests (RFC 2131): 192.168.0.N, N from the MAC address (2..251), mask
// 255.255.255.0, router and DNS 192.168.0.254. Two PCs (or two instances with different GT4_NET_MAC) get different
// addresses in the same subnet. The replies arrive through the receiver at the next socket poll, never inside a send.

constexpr std::uint8_t kServerMac[6] = {0x02, 0x00, 0x00, 0x00, 0x00, 0xFE};
constexpr std::uint8_t kServerIp[4] = {192, 168, 0, 254};
std::deque<std::vector<std::uint8_t>> g_local_frames;

std::array<std::uint8_t, 4> dhcp_client_ip() {
    const unsigned host = 2u + ((static_cast<unsigned>(g_mac[4]) << 8) | g_mac[5]) % 250u;
    return {192, 168, 0, static_cast<std::uint8_t>(host)};
}

std::uint16_t ip_checksum(const std::uint8_t *header, std::size_t length) {
    std::uint32_t sum = 0;
    for (std::size_t i = 0; i + 1 < length; i += 2) sum += (std::uint32_t{header[i]} << 8) | header[i + 1];
    while (sum >> 16) sum = (sum & 0xFFFFu) + (sum >> 16);
    return static_cast<std::uint16_t>(~sum);
}

// The DHCP message type (option 53) of a BOOTP request, 0 when there is none.
std::uint8_t dhcp_message_type(const std::uint8_t *options, std::size_t length) {
    for (std::size_t i = 0; i < length;) {
        const std::uint8_t code = options[i];
        if (code == 255) break;
        if (code == 0) {
            ++i;
            continue;
        }
        if (i + 1 >= length) break;
        const std::uint8_t size = options[i + 1];
        if (code == 53 && size >= 1 && i + 2 < length) return options[i + 2];
        i += 2u + size;
    }
    return 0;
}

// True when the frame was a DHCP request (answered here and not sent on).
bool answer_dhcp(const std::uint8_t *frame, std::uint32_t length) {
    constexpr std::uint32_t kEth = 14, kIp = 20, kUdp = 8, kBootp = 236;
    if (length < kEth + kIp + kUdp + kBootp + 4) return false;
    if (frame[12] != 0x08 || frame[13] != 0x00) return false;              // IPv4
    const std::uint8_t *ip = frame + kEth;
    if ((ip[0] >> 4) != 4 || ip[9] != 17) return false;                     // UDP
    const std::uint32_t ip_header = (ip[0] & 0x0Fu) * 4u;
    const std::uint8_t *udp = ip + ip_header;
    if (kEth + ip_header + kUdp + kBootp + 4 > length) return false;
    if (((udp[0] << 8) | udp[1]) != 68 || ((udp[2] << 8) | udp[3]) != 67) return false;
    const std::uint8_t *bootp = udp + kUdp;
    if (bootp[0] != 1 || bootp[236] != 0x63 || bootp[237] != 0x82 || bootp[238] != 0x53 || bootp[239] != 0x63) return false;
    const std::size_t options_length = length - (kEth + ip_header + kUdp + kBootp + 4);
    const std::uint8_t type = dhcp_message_type(bootp + kBootp + 4, options_length);
    std::uint8_t reply_type = 0;
    if (type == 1) reply_type = 2;      // DISCOVER -> OFFER
    else if (type == 3) reply_type = 5; // REQUEST -> ACK
    else return true;                   // RELEASE, DECLINE, INFORM: nothing to answer, nothing to send on

    const auto client = dhcp_client_ip();
    std::vector<std::uint8_t> out(kEth + kIp + kUdp + 300, 0);
    std::memset(out.data(), 0xFF, 6); // broadcast: the client has no address yet
    std::memcpy(out.data() + 6, kServerMac, 6);
    out[12] = 0x08;
    std::uint8_t *oip = out.data() + kEth;
    std::uint8_t *oudp = oip + kIp;
    std::uint8_t *obootp = oudp + kUdp;
    obootp[0] = 2; // BOOTREPLY
    obootp[1] = 1;
    obootp[2] = 6;
    std::memcpy(obootp + 4, bootp + 4, 4);   // xid
    std::memcpy(obootp + 10, bootp + 10, 2); // flags
    std::memcpy(obootp + 16, client.data(), 4); // yiaddr
    std::memcpy(obootp + 20, kServerIp, 4);     // siaddr
    std::memcpy(obootp + 28, bootp + 28, 16);   // chaddr
    std::uint8_t *o = obootp + kBootp;
    const std::uint8_t magic[4] = {0x63, 0x82, 0x53, 0x63};
    std::memcpy(o, magic, 4);
    o += 4;
    const auto option = [&o](std::uint8_t code, const std::uint8_t *data, std::uint8_t size) {
        *o++ = code;
        *o++ = size;
        std::memcpy(o, data, size);
        o += size;
    };
    const std::uint8_t lease[4] = {0x00, 0x01, 0x51, 0x80}; // one day
    const std::uint8_t mask[4] = {255, 255, 255, 0};
    option(53, &reply_type, 1);
    option(54, kServerIp, 4);
    option(51, lease, 4);
    option(1, mask, 4);
    option(3, kServerIp, 4);
    option(6, kServerIp, 4);
    *o = 255;
    const std::uint16_t udp_length = static_cast<std::uint16_t>(kUdp + 300);
    oudp[1] = 67;
    oudp[3] = 68;
    oudp[4] = static_cast<std::uint8_t>(udp_length >> 8);
    oudp[5] = static_cast<std::uint8_t>(udp_length);
    const std::uint16_t total = static_cast<std::uint16_t>(kIp + udp_length);
    oip[0] = 0x45;
    oip[2] = static_cast<std::uint8_t>(total >> 8);
    oip[3] = static_cast<std::uint8_t>(total);
    oip[8] = 64;
    oip[9] = 17;
    std::memcpy(oip + 12, kServerIp, 4);
    std::memset(oip + 16, 0xFF, 4);
    const std::uint16_t sum = ip_checksum(oip, kIp);
    oip[10] = static_cast<std::uint8_t>(sum >> 8);
    oip[11] = static_cast<std::uint8_t>(sum);
    g_local_frames.push_back(std::move(out));
    log("DHCP %s: 192.168.0.%u", reply_type == 2 ? "offer" : "ack", client[3]);
    return true;
}

// True when the frame was an ARP request for the virtual server (192.168.0.254, the router and DNS the DHCP replies
// name): it is answered here, from kServerMac, so a console that looks the router up gets an answer; nothing is sent on.
bool answer_arp(const std::uint8_t *frame, std::uint32_t length) {
    if (length < 42 || frame[12] != 0x08 || frame[13] != 0x06) return false;
    const std::uint8_t *arp = frame + 14;
    if (arp[7] != 1 || std::memcmp(arp + 24, kServerIp, 4) != 0) return false; // request for 192.168.0.254
    std::vector<std::uint8_t> out(60, 0);
    std::memcpy(out.data(), arp + 8, 6); // to the asker
    std::memcpy(out.data() + 6, kServerMac, 6);
    out[12] = 0x08;
    out[13] = 0x06;
    std::uint8_t *reply = out.data() + 14;
    std::memcpy(reply, arp, 6); // hardware and protocol types and sizes
    reply[6] = 0;
    reply[7] = 2; // reply
    std::memcpy(reply + 8, kServerMac, 6);
    std::memcpy(reply + 14, kServerIp, 4);
    std::memcpy(reply + 18, arp + 8, 10); // asker's MAC and IP
    g_local_frames.push_back(std::move(out));
    return true;
}

// ---- transport ----

// The adaptor exists only when the player turned the LAN on (GT4_NET=1, set by the launcher) or named a peer. Off, the
// DEV9 window is not answered, exactly as without this file: no socket, nothing changes for the game.
bool network_enabled() {
    static const bool enabled = [] {
        const char *net = std::getenv("GT4_NET");
        return (net && *net == '1') || std::getenv("GT4_NET_PEER") || std::getenv("GT4_NET_PEERS");
    }();
    return enabled;
}

// A switch that is on unless its variable is "0" (the fixes the LAN needs; "0" is for A/B tests).
bool on_unless_zero(const char *name) {
    const char *value = std::getenv(name);
    return !value || *value != '0';
}

std::string address_text(const sockaddr_in &address) {
    char text[64] = {};
    inet_ntop(AF_INET, &address.sin_addr, text, sizeof text);
    return std::string(text) + ":" + std::to_string(ntohs(address.sin_port));
}

bool same_address(const sockaddr_in &a, const sockaddr_in &b) {
    return a.sin_addr.s_addr == b.sin_addr.s_addr && a.sin_port == b.sin_port;
}

// Senders accepted without being named: loopback, the private ranges (10/8, 172.16/12, 192.168/16), link-local
// (169.254/16) and the carrier-grade NAT range 100.64/10 that Tailscale and similar private networks use. A sender on
// the public internet is ignored unless it was named, so an open port does not let strangers into the game's network.
bool private_address(const sockaddr_in &address) {
    const std::uint32_t ip = ntohl(address.sin_addr.s_addr);
    return (ip >> 24) == 127 || (ip >> 24) == 10 || (ip >> 20) == 0xAC1 || (ip >> 16) == 0xC0A8 ||
           (ip >> 16) == 0xA9FE || (ip >> 22) == (0x64400000u >> 22);
}

std::size_t add_peer(const sockaddr_in &address, bool named) {
    for (std::size_t i = 0; i < g_peers.size(); ++i)
        if (same_address(g_peers[i].address, address)) {
            g_peers[i].named = g_peers[i].named || named;
            return i;
        }
    g_peers.push_back(Peer{address, named, false});
    return g_peers.size() - 1;
}

// One "host[:port]" from GT4_NET_PEER or GT4_NET_PEERS (comma or space separated); the port defaults to ours.
void add_named_peer(const std::string &text) {
    if (text.empty()) return;
    const auto colon = text.rfind(':');
    const std::string host = colon == std::string::npos ? text : text.substr(0, colon);
    const unsigned short port =
        static_cast<unsigned short>(colon == std::string::npos ? g_port : std::atoi(text.c_str() + colon + 1));
    addrinfo hints{}, *found = nullptr;
    hints.ai_family = AF_INET;
    hints.ai_socktype = SOCK_DGRAM;
    if (getaddrinfo(host.c_str(), nullptr, &hints, &found) != 0 || !found) {
        log("peer %s: address not found", text.c_str());
        return;
    }
    sockaddr_in address = *reinterpret_cast<sockaddr_in *>(found->ai_addr);
    address.sin_port = htons(port);
    freeaddrinfo(found);
    add_peer(address, true);
    log("peer %s (%s)", text.c_str(), address_text(address).c_str());
}

void add_named_peers(const char *list) {
    if (!list) return;
    std::string item;
    for (const char *c = list;; ++c) {
        if (*c == ',' || *c == ' ' || *c == ';' || *c == '\0') {
            add_named_peer(item);
            item.clear();
            if (!*c) break;
        } else {
            item += *c;
        }
    }
}

void open_socket() {
    if (g_socket != INVALID_SOCKET) return;
    WSADATA wsa;
    if (WSAStartup(MAKEWORD(2, 2), &wsa) != 0) return;
    g_socket = socket(AF_INET, SOCK_DGRAM, IPPROTO_UDP);
    if (g_socket == INVALID_SOCKET) return;
    u_long nonblocking = 1;
    ioctlsocket(g_socket, FIONBIO, &nonblocking);
    // A send to a port nobody listens on yet (the other instance starts later) makes Windows report WSAECONNRESET on
    // a later recvfrom; a LAN cable reports nothing, so turn that off.
    constexpr DWORD kSioUdpConnReset = 0x9800000Cu;  // SIO_UDP_CONNRESET (_WSAIOW(IOC_VENDOR, 12))
    BOOL report_reset = FALSE;
    DWORD returned = 0;
    WSAIoctl(g_socket, kSioUdpConnReset, &report_reset, sizeof report_reset, nullptr, 0, &returned, nullptr, nullptr);
    const char *port_text = std::getenv("GT4_NET_PORT");
    g_port = static_cast<unsigned short>(port_text ? std::atoi(port_text) : 31800);
    sockaddr_in local{};
    local.sin_family = AF_INET;
    local.sin_addr.s_addr = htonl(INADDR_ANY);
    local.sin_port = htons(g_port);
    if (bind(g_socket, reinterpret_cast<sockaddr *>(&local), sizeof local) != 0)
        log("cannot listen on UDP port %u (error %d)", g_port, WSAGetLastError());
    // GT4_NET_DISCOVERY=0 keeps the frames off the local network's broadcast address (named peers only).
    g_lan_broadcast = on_unless_zero("GT4_NET_DISCOVERY");
    if (g_lan_broadcast) {
        BOOL broadcast = TRUE;
        setsockopt(g_socket, SOL_SOCKET, SO_BROADCAST, reinterpret_cast<const char *>(&broadcast), sizeof broadcast);
    }
    add_named_peers(std::getenv("GT4_NET_PEER"));
    add_named_peers(std::getenv("GT4_NET_PEERS"));
    log("adaptor MAC %02X:%02X:%02X:%02X:%02X:%02X, UDP port %u, %zu named peer(s), local network discovery %s",
        g_mac[0], g_mac[1], g_mac[2], g_mac[3], g_mac[4], g_mac[5], g_port, g_peers.size(),
        g_lan_broadcast ? "on" : "off");
}

// GT4_NET_TRACE: one line for each of the first frames each way (addresses, type, IP protocol and ports).
void trace_frame(const char *direction, const std::uint8_t *f, std::uint32_t length) {
    static const bool enabled = [] {
        const char *value = std::getenv("GT4_NET_TRACE");
        return value && *value && *value != '0';
    }();
    static unsigned count = 0;
    if (!enabled || length < 14 || count++ >= 40000u) return;
    const unsigned type = (f[12] << 8) | f[13];
    char text[320];
    int n = std::snprintf(text, sizeof text, "%s %u bytes %02X:%02X:%02X:%02X:%02X:%02X <- %02X:%02X:%02X:%02X:%02X:%02X type %04X",
                          direction, length, f[0], f[1], f[2], f[3], f[4], f[5], f[6], f[7], f[8], f[9], f[10], f[11], type);
    if (type == 0x0806 && length >= 42) {
        n += std::snprintf(text + n, sizeof text - n, " ARP op %u %u.%u.%u.%u asks %u.%u.%u.%u", f[21], f[28], f[29], f[30],
                           f[31], f[38], f[39], f[40], f[41]);
    } else if (type == 0x0800 && length >= 34) {
        const std::uint8_t *ip = f + 14;
        n += std::snprintf(text + n, sizeof text - n, " IP %u.%u.%u.%u -> %u.%u.%u.%u proto %u", ip[12], ip[13], ip[14], ip[15],
                           ip[16], ip[17], ip[18], ip[19], ip[9]);
        const std::uint32_t header = (ip[0] & 0x0Fu) * 4u;
        if ((ip[9] == 17 || ip[9] == 6) && length >= 14 + header + 4)
            n += std::snprintf(text + n, sizeof text - n, " ports %u -> %u", (ip[header] << 8) | ip[header + 1],
                               (ip[header + 2] << 8) | ip[header + 3]);
        // Checksums as a receiving stack checks them: 0 = good (a UDP checksum field of 0 means "none").
        const std::uint32_t ip_total = (ip[2] << 8) | ip[3];
        if (ip_total >= header && 14 + ip_total <= length) {
            const unsigned ip_sum = ip_checksum(ip, header);
            unsigned udp_sum = 0;
            if (ip[9] == 17 && ip_total >= header + 8 && ((ip[header + 6] << 8) | ip[header + 7]) != 0) {
                const std::uint32_t udp_length = ip_total - header;
                std::uint32_t sum = (ip[12] << 8 | ip[13]) + (ip[14] << 8 | ip[15]) + (ip[16] << 8 | ip[17]) +
                                    (ip[18] << 8 | ip[19]) + 17u + udp_length;
                const std::uint8_t *u = ip + header;
                for (std::uint32_t i = 0; i < udp_length; i += 2)
                    sum += (std::uint32_t{u[i]} << 8) | (i + 1 < udp_length ? u[i + 1] : 0u);
                while (sum >> 16) sum = (sum & 0xFFFFu) + (sum >> 16);
                udp_sum = static_cast<std::uint16_t>(~sum);
            }
            std::snprintf(text + n, sizeof text - n, " ipsum %s udpsum %s", ip_sum ? "BAD" : "ok", udp_sum ? "BAD" : "ok");
        }
    }
    log("%s", text);
    // The payload of the first few frames of each size, as hex (what a LAN game announces).
    // GT4_NET_TRACE=2 dumps every IP frame's payload.
    static const bool every_payload = std::atoi(std::getenv("GT4_NET_TRACE")) >= 2;
    static std::vector<std::uint32_t> dumped;
    if ((every_payload || (std::count(dumped.begin(), dumped.end(), length) < 2 && dumped.size() < 24)) && type == 0x0800) {
        dumped.push_back(length);
        std::string hex;
        for (std::uint32_t i = 42; i < length && i < 42 + 200; ++i) {
            char byte[4];
            std::snprintf(byte, sizeof byte, "%02X", f[i]);
            hex += byte;
        }
        log("  payload %s", hex.c_str());
    }
}

void send_to(const sockaddr_in &address, const std::uint8_t *frame, std::uint32_t length) {
    sendto(g_socket, reinterpret_cast<const char *>(frame), static_cast<int>(length), 0,
           reinterpret_cast<const sockaddr *>(&address), sizeof address);
}

// The peer a MAC address was last seen from, or -1.
int peer_of_mac(const std::uint8_t *mac) {
    for (const LearnedMac &learned : g_learned_macs)
        if (std::memcmp(learned.mac.data(), mac, 6) == 0) return static_cast<int>(learned.peer);
    return -1;
}

void learn_mac(const std::uint8_t *mac, std::size_t peer) {
    if (mac[0] & 1) return;  // a multicast source is not an adaptor
    for (LearnedMac &learned : g_learned_macs)
        if (std::memcmp(learned.mac.data(), mac, 6) == 0) {
            learned.peer = peer;
            return;
        }
    LearnedMac learned;
    std::memcpy(learned.mac.data(), mac, 6);
    learned.peer = peer;
    g_learned_macs.push_back(learned);
    log("console %02X:%02X:%02X:%02X:%02X:%02X is at %s", mac[0], mac[1], mac[2], mac[3], mac[4], mac[5],
        address_text(g_peers[peer].address).c_str());
}

void send_frame(const std::uint8_t *frame, std::uint32_t length) {
    trace_frame("tx", frame, length);
    if (loopback()) {
        receive(frame, length);
        return;
    }
    if (answer_dhcp(frame, length) || answer_arp(frame, length)) return;
    if (g_socket == INVALID_SOCKET || length < 14) return;
    // A known destination goes to its own peer; broadcasts, multicasts and unknown ones go everywhere.
    const int known = peer_of_mac(frame);
    if (known >= 0) {
        send_to(g_peers[static_cast<std::size_t>(known)].address, frame, length);
    } else {
        for (const Peer &peer : g_peers) send_to(peer.address, frame, length);
        if (g_lan_broadcast) {
            sockaddr_in everyone{};
            everyone.sin_family = AF_INET;
            everyone.sin_addr.s_addr = htonl(INADDR_BROADCAST);
            everyone.sin_port = htons(g_port);
            send_to(everyone, frame, length);
        }
    }
    if (++g_sent == 1 || g_sent % 1000 == 0) log("sent %llu frames", static_cast<unsigned long long>(g_sent));
}

// RTINETB receive retry (on with the LAN; GT4_NET_RECV_PATCH=0 turns it off). The reader thread of RTINETB (IOP thread
// 0x1A88, priority 63) can call sceInetRecvFrom before the sender thread has opened the socket; the -508 it gets went to
// the EE as an error record and the EE stopped reading, so two consoles never paired. Here a failed sceInetRecvFrom
// waits about 200 ms and reports nothing instead. The module is found by its message string, then the code by its
// own instructions (Spec II 1.10 has them at module offset 0x2F68, GT4 v2.00 at 0x2A08: the same 64 instructions):
//   J+0x00  j J+0x88               after printing the failure (the patched jump)
//   J+0x7C  move s0, zero          s0 = 0, DelayThread(2000), return 0: otherwise unreachable (the mode is 0 or 1)
//   J+0x84  addiu a0, zero, 2000
//   J+0x88  beqz s0, ...
std::uint32_t rtinetb_failure_jump(const std::uint8_t *ram, std::uint32_t message) {
    auto word = [ram](std::uint32_t a) { std::uint32_t v; std::memcpy(&v, ram + a, 4); return v; };
    const std::uint32_t first = message > 0x8000u ? message - 0x8000u : 0u;
    for (std::uint32_t j = first; j < message; j += 4) {
        if (word(j) == (0x08000000u | ((j + 0x88u) >> 2)) && word(j + 0x7Cu) == 0x00008021u &&
            word(j + 0x84u) == 0x240407D0u && word(j + 0x88u) == 0x12000044u)
            return j;
    }
    return 0;
}

void patch_rtinetb_recv() {
    static bool done = false;
    static const bool enabled = [] {
        return on_unless_zero("GT4_NET_RECV_PATCH");
    }();
    if (done || !enabled) return;
    static const char kMessage[] = "RECV/%s: sceInetRecvFrom() failed, ";
    const std::uint8_t *ram = iop::ram_ptr(0);
    for (std::uint32_t a = 0x80000; a + sizeof kMessage < iop::kRamSize; a += 4) {
        if (std::memcmp(ram + a, kMessage, sizeof kMessage - 1) != 0) continue;
        done = true;
        const std::uint32_t jump = rtinetb_failure_jump(ram, a);
        if (!jump) {
            log("RTINETB message at 0x%08X: the receive failure code was not found, not patched", a);
            return;
        }
        // Jump to the wait instead of the report, and wait about 200 ms there instead of 2 ms: a retry while the send
        // thread is still opening the socket blocks in sceInetRecvFrom and is never woken once the socket is open.
        const std::uint32_t to_wait = 0x08000000u | ((jump + 0x7Cu) >> 2);
        const std::uint32_t longer = 0x3C040003u;  // lui a0, 3: 196608 microseconds
        std::memcpy(iop::ram_ptr(jump), &to_wait, 4);
        std::memcpy(iop::ram_ptr(jump + 0x84u), &longer, 4);
        log("RTINETB receive failure at 0x%08X: a failed RecvFrom now waits about 200 ms instead of reporting", jump);
        return;
    }
}

// Race load wait fix (on with the LAN; GT4_NET_SYNC_FIX=0 turns it off): the Spec II LAN race loader (0x107EB8) sets member state 2 and waits for every member to reach it
// through 0x474D98, which passes the session timeout at 0x676A5C straight to a millisecond wait (0x474BA8). Every other
// reader multiplies that value by 1000 (it holds 32: seconds), so the console that finishes loading first gives up
// after 32 ms and drops back to Course Select while the other one starts the race. While a member is between
// "Pre-Grid done" (state 1) and the end of that wait, the value reads 32000 instead; it is put back right after.
void fix_race_load_timeout() {
    static const bool on = [] {
        return on_unless_zero("GT4_NET_SYNC_FIX");
    }();
    if (!on) return;
    constexpr std::uint32_t kManager = 0x672C80u, kTimeout = 0x676A5Cu, kLoad = 0x474DC0u;
    auto word = [](std::uint32_t a) { std::uint32_t v; std::memcpy(&v, ps2::g_ram + a, 4); return v; };
    static int checked = -1;
    if (checked < 0) {
        checked = word(kLoad) == 0x8C666A5Cu ? 1 : 0;  // lw a2, 27228(v1): the Spec II loader
        log("race load timeout fix %s", checked ? "armed" : "not applied (code differs)");
    }
    if (!checked) return;
    bool loading = word(kManager + 3408) != 0;  // a member-state wait is running
    for (std::uint32_t slot = 0; slot < 4; ++slot)
        if (ps2::g_ram[kManager + 5432 + slot * 224] == 1) loading = true;
    static std::uint32_t saved = 0;
    const std::uint32_t now = word(kTimeout);
    if (loading && !saved && now && now < 1000) {
        saved = now;
        const std::uint32_t longer = now * 1000;
        std::memcpy(ps2::g_ram + kTimeout, &longer, 4);
        log("race load: member wait timeout %u -> %u ms", now, longer);
    } else if (!loading && saved) {
        if (now == saved * 1000) std::memcpy(ps2::g_ram + kTimeout, &saved, 4);
        log("race load: timeout back to %u", saved);
        saved = 0;
    }
}

// GT4_NET_SYNC_WATCH=1 (experimental, Spec II addresses): logs the race start barrier of the EE's NetObject
// manager at 0x672C80 whenever it changes: lowest and highest member state, pending sync, start time, and each
// member record's state and sync counter (224-byte records from +5432).
void watch_race_sync() {
    static const bool on = [] {
        const char *value = std::getenv("GT4_NET_SYNC_WATCH");
        return value && *value == '1';
    }();
    if (!on) return;
    constexpr std::uint32_t kManager = 0x672C80u;
    auto word = [](std::uint32_t a) { std::uint32_t v; std::memcpy(&v, ps2::g_ram + a, 4); return v; };
    char line[768];
    int n = std::snprintf(line, sizeof line, "min %u max %u pending %u start %u me %d game %u members %u timeout %u |",
                          word(kManager + 3412), word(kManager + 3416), word(kManager + 3420), word(kManager + 3320),
                          static_cast<int>(word(kManager + 4752)), word(kManager + 4768), word(kManager + 5300),
                          word(0x676A5Cu));
    // Error queue (0x46FF30 appends codes at +1740) and the host flags 0x470250 reads.
    n += std::snprintf(line + n, sizeof line - n, " err %u %u %u: %u %u %u | host %u %u %u %u |", word(kManager + 1740),
                       word(kManager + 1744), word(kManager + 1748), word(kManager + 1752), word(kManager + 1756),
                       word(kManager + 1760), word(kManager + 336), word(kManager + 344), word(kManager + 580),
                       word(kManager + 584));
    for (std::uint32_t slot = 0; slot < 4 && n > 0 && n < static_cast<int>(sizeof line); ++slot) {
        const std::uint8_t *r = ps2::g_ram + kManager + 5432 + slot * 224;
        n += std::snprintf(line + n, sizeof line - n, " [%u] st %u sync %u/%u seq %u", slot, r[0], r[1], r[2], r[58]);
    }
    static std::string last;
    if (last != line) {
        last = line;
        log("race sync: %s", line);
    }
    // The LAN race object (vtable 0x6B3130 at +100); its run loop (0x1E7E08) ends when +744 says finished and
    // leaves the outcome at +3492. Found by scanning EE RAM now and then while none is known.
    static std::uint32_t race = 0;
    static std::uint64_t ticks = 0;
    constexpr std::uint32_t kRaceVtable = 0x6B3130u;
    if (race && word(race + 100) != kRaceVtable) {
        log("race object at 0x%08X gone", race);
        race = 0;
    }
    // Scan often while a race is loading or running: the highest member state is enough to tell.
    std::uint32_t my_state = 0;
    for (std::uint32_t slot = 0; slot < 4; ++slot)
        my_state = std::max<std::uint32_t>(my_state, ps2::g_ram[kManager + 5432 + slot * 224]);
    const std::uint32_t every = (my_state >= 2 && my_state <= 4) ? 25 : 2000;
    if (!race && ++ticks % every == 0) {
        for (std::uint32_t a = 0x100000u; a < 0x2000000u; a += 4)
            if (word(a) == kRaceVtable && a >= 100 && word(a - 100 + 3492) < 64) { race = a - 100; break; }
        if (race) log("race object at 0x%08X", race);
    }
    if (race) {
        char fields[160];
        std::snprintf(fields, sizeof fields, "outcome %u | %u %u %u %u", word(race + 3492), word(race + 3488),
                      word(race + 3496), word(race + 3500), word(race + 3504));
        static std::string last_race;
        if (last_race != fields) {
            last_race = fields;
            log("race object: %s", fields);
        }
    }
}

void poll_socket() {
    g_poll_scheduled = false;
    patch_rtinetb_recv();
    fix_race_load_timeout();
    watch_race_sync();
    static std::uint64_t polls = 0;
    if (++polls % 20000 == 0 && std::getenv("GT4_NET_TRACE"))
        log("socket poll %llu: sent %llu, received %llu", static_cast<unsigned long long>(polls),
            static_cast<unsigned long long>(g_sent), static_cast<unsigned long long>(g_received));
    while (!g_local_frames.empty()) {
        const std::uint32_t mode0 = (std::uint32_t{g.emac3[kE3Mode0 / 2]} << 16) | g.emac3[kE3Mode0 / 2 + 1];
        if (mode0 & (1u << 27)) {
            const std::vector<std::uint8_t> &reply = g_local_frames.front();
            receive(reply.data(), static_cast<std::uint32_t>(reply.size()));
        }
        g_local_frames.pop_front();
    }
    if (g_socket != INVALID_SOCKET) {
        std::uint8_t frame[2048];
        for (int i = 0; i < 16; ++i) {
            sockaddr_in from{};
            int from_size = sizeof from;
            const int n = recvfrom(g_socket, reinterpret_cast<char *>(frame), sizeof frame, 0,
                                   reinterpret_cast<sockaddr *>(&from), &from_size);
            if (n <= 0) {
                const int error = n < 0 ? WSAGetLastError() : 0;
                if (n == 0 || error == WSAEWOULDBLOCK) break;
                static unsigned errors = 0;
                if (++errors <= 20 || errors % 1000 == 0) log("recvfrom error %d (%u so far)", error, errors);
                continue;
            }
            if (n < 14) continue;
            // Our own broadcasts come back to us; frames for another console's address are not ours either.
            if (std::memcmp(frame + 6, g_mac.data(), 6) == 0) continue;
            if (!(frame[0] & 1) && std::memcmp(frame, g_mac.data(), 6) != 0) continue;
            std::size_t peer = g_peers.size();
            for (std::size_t p = 0; p < g_peers.size(); ++p)
                if (same_address(g_peers[p].address, from)) peer = p;
            if (peer == g_peers.size()) {
                if (!private_address(from)) {
                    static unsigned refused = 0;
                    if (++refused <= 5) log("frame from %s ignored: a public address that was not named", address_text(from).c_str());
                    continue;
                }
                peer = add_peer(from, false);
            }
            if (!g_peers[peer].heard) {
                g_peers[peer].heard = true;
                log("peer %s answers", address_text(from).c_str());
            }
            learn_mac(frame + 6, peer);
            // Accept frames only while the receiver runs.
            const std::uint32_t mode0 = (std::uint32_t{g.emac3[kE3Mode0 / 2]} << 16) | g.emac3[kE3Mode0 / 2 + 1];
            trace_frame((mode0 & (1u << 27)) ? "rx" : "rx (receiver off, dropped)", frame, static_cast<std::uint32_t>(n));
            if (mode0 & (1u << 27)) {
                receive(frame, static_cast<std::uint32_t>(n));
                if (++g_received == 1 || g_received % 1000 == 0)
                    log("received %llu frames", static_cast<unsigned long long>(g_received));
            }
        }
    }
    g_poll_scheduled = true;
    iop::kernel::schedule(iop::kernel::now() + iop::kernel::usec_to_cycles(500), poll_socket);
}

// ---- transmit ----

void transmit() {
    for (unsigned guard = 0; guard < kBdCount; ++guard) {
        Bd bd = bd_at(g.tx_bd, g.tx_index);
        if (!(bd.ctrl_stat & kBdTxReady)) break;
        std::uint8_t frame[kTxBufferSize];
        const std::uint32_t length = std::min<std::uint32_t>(bd.length, kTxBufferSize);
        const std::uint32_t start = (bd.pointer - kTxBufferBase) % kTxBufferSize;
        for (std::uint32_t i = 0; i < length; ++i) frame[i] = g.tx_buffer[(start + i) % kTxBufferSize];
        bd.ctrl_stat = 0; // sent, no error bits
        set_bd(g.tx_bd, g.tx_index, bd);
        g.tx_index = (g.tx_index + 1) % kBdCount;
        if (g.tx_frames) --g.tx_frames;
        send_frame(frame, length);
        raise(kIntrTxEnd);
    }
    raise(kIntrTxDnv);
}

// ---- EMAC3 and PHY ----

std::uint32_t emac3(std::uint32_t reg) { return (std::uint32_t{g.emac3[reg / 2]} << 16) | g.emac3[reg / 2 + 1]; }
void set_emac3(std::uint32_t reg, std::uint32_t v) {
    g.emac3[reg / 2] = static_cast<std::uint16_t>(v >> 16);
    g.emac3[reg / 2 + 1] = static_cast<std::uint16_t>(v);
}

void phy_reset() {
    g.phy = {};
    g.phy[0] = 0x3100;                 // BMCR: 100 Mb/s, autonegotiation, full duplex
    g.phy[1] = 0x7809 | 0x0004 | 0x0020; // BMSR: abilities, link up, autonegotiation complete
    g.phy[2] = 0x2000;                 // PHYIDR1 (National Semiconductor OUI)
    g.phy[3] = 0x5C21;                 // PHYIDR2: DP83846A, revision 1
    g.phy[4] = 0x01E1;                 // ANAR
    g.phy[5] = 0x45E1;                 // ANLPAR: partner 100 full duplex, acknowledged
    g.phy[6] = 0x0001;                 // ANER
    g.phy[0x10] = 0x0015;              // PHYSTS: link, autonegotiation complete, full duplex, 100 Mb/s
}

void emac3_written(std::uint32_t reg) {
    std::uint32_t v = emac3(reg);
    switch (reg) {
    case kE3Mode0:
        if (v & kE3SoftReset) {
            g.emac3 = {};
            g.tx_index = g.rx_index = 0;
            v = 0;
        }
        set_emac3(reg, v);
        break;
    case kE3TxMode0:
        if (v & (kE3TxGnp0 | kE3TxGnp1)) {
            set_emac3(reg, v & ~(kE3TxGnp0 | kE3TxGnp1));
            transmit();
        }
        break;
    case kE3IntrStat:
        break; // handled as write-one-to-clear in write_emac3
    case kE3StaCtrl: {
        const unsigned phy_reg = v & 0x1Fu;
        if (v & kPhyWrite) {
            std::uint16_t data = static_cast<std::uint16_t>(v >> 16);
            if (phy_reg == 0 && (data & kBmcrReset)) {
                phy_reset();
            } else if (phy_reg < g.phy.size() && phy_reg != 1 && phy_reg != 2 && phy_reg != 3) {
                g.phy[phy_reg] = data;
            }
            set_emac3(reg, (v & 0xFFFFu) | kPhyOpComplete);
        } else if (v & kPhyRead) {
            const std::uint16_t data = phy_reg < g.phy.size() ? g.phy[phy_reg] : 0;
            set_emac3(reg, (std::uint32_t{data} << 16) | (v & 0xFFFFu) | kPhyOpComplete);
        }
        break;
    }
    default:
        break;
    }
    update_irq();
}

std::uint32_t read_emac3(std::uint32_t offset, unsigned size) {
    if (!g_logged_start) {
        g_logged_start = true;
        log("the SMAP driver is talking to the adaptor");
    }
    const std::uint32_t reg = offset & ~3u;
    std::uint32_t logical = emac3(reg);
    if (reg == kE3Mode0) logical |= kE3RxIdle | kE3TxIdle;
    if (size == 4) return (logical >> 16) | (logical << 16);
    return (offset & 2u) ? (logical & 0xFFFFu) : (logical >> 16);
}

void write_emac3(std::uint32_t offset, std::uint32_t value, unsigned size) {
    const std::uint32_t reg = offset & ~3u;
    if (reg == kE3IntrStat) {
        std::uint32_t clear = 0;
        if (size == 4) clear = (value >> 16) | (value << 16);
        else clear = (offset & 2u) ? (value & 0xFFFFu) : (value << 16);
        set_emac3(reg, emac3(reg) & ~clear);
        update_irq();
        return;
    }
    if (size == 4) {
        set_emac3(reg, (value >> 16) | (value << 16));
        emac3_written(reg);
        return;
    }
    g.emac3[offset / 2] = static_cast<std::uint16_t>(value);
    if (offset & 2u) emac3_written(reg); // the low half completes a write (high half first)
}

// ---- FIFOs ----

std::uint32_t pop_rx32() {
    std::uint32_t v = 0;
    for (int i = 0; i < 4; ++i) v |= std::uint32_t{g.rx_buffer[(g.rx_rd + i) % kRxBufferSize]} << (8 * i);
    g.rx_rd = (g.rx_rd + 4) % kRxBufferSize;
    return v;
}

void push_tx32(std::uint32_t v) {
    for (int i = 0; i < 4; ++i) g.tx_buffer[(g.tx_wr + i) % kTxBufferSize] = static_cast<std::uint8_t>(v >> (8 * i));
    g.tx_wr = (g.tx_wr + 4) % kTxBufferSize;
}

// ---- SPEED/SMAP register file ----

std::uint32_t read_speed(std::uint32_t offset, unsigned size) {
    if (offset >= kEmac3Base && offset < kEmac3End) return read_emac3(offset - kEmac3Base, size);
    if (offset >= kTxBdBase && offset < kRxBdBase) {
        std::uint32_t v = 0;
        std::memcpy(&v, g.tx_bd.data() + (offset - kTxBdBase), size);
        return v;
    }
    if (offset >= kRxBdBase && offset < kBdEnd) {
        std::uint32_t v = 0;
        std::memcpy(&v, g.rx_bd.data() + (offset - kRxBdBase), size);
        return v;
    }
    switch (offset) {
    case kSpdRev: return 0;
    case kSpdRev1: return kSpdRevision;
    case kSpdRev3: return kSpdCapsSmap;
    case kSpdRev8: return 0;
    case 0x20: return 1; // official adaptors read 1 here
    case kSpdIntrStat: return spd_intr_stat();
    case kSpdIntrMask: return g.spd[kSpdIntrMask / 2];
    case kSpdPioDir: return g.pio_dir;
    case kSpdPioData: return (g.pio_out & ~0x10u) | (g.ee_bit_out ? 0x10u : 0u);
    case kSmapBdMode: return g.bd_mode;
    case kTxFifoCtrl: return g.tx_ctrl;
    case kTxFifoWrPtr: return g.tx_wr;
    case kTxFifoSize: return g.tx_size;
    case kTxFifoFrameCnt: return g.tx_frames;
    case kRxFifoCtrl: return g.rx_ctrl;
    case kRxFifoRdPtr: return kRxBufferBase + g.rx_rd;
    case kRxFifoSize: return g.rx_size;
    case kRxFifoFrameCnt: return g.rx_frames;
    case kRxFifoData: return pop_rx32();
    default: break;
    }
    if (offset < 0x100) {
        std::uint32_t v = g.spd[offset / 2];
        if (offset & 1u) v >>= 8;
        return v;
    }
    return 0;
}

void write_speed(std::uint32_t offset, std::uint32_t value, unsigned size) {
    if (offset >= kEmac3Base && offset < kEmac3End) {
        write_emac3(offset - kEmac3Base, value, size);
        return;
    }
    if (offset >= kTxBdBase && offset < kRxBdBase) {
        std::memcpy(g.tx_bd.data() + (offset - kTxBdBase), &value, size);
        return;
    }
    if (offset >= kRxBdBase && offset < kBdEnd) {
        std::memcpy(g.rx_bd.data() + (offset - kRxBdBase), &value, size);
        return;
    }
    switch (offset) {
    case kSpdIntrMask:
        g.spd[kSpdIntrMask / 2] = static_cast<std::uint16_t>(value);
        update_irq();
        return;
    case kSpdPioDir: g.pio_dir = static_cast<std::uint8_t>(value); return;
    case kSpdPioData:
        g.pio_out = static_cast<std::uint8_t>(value);
        eeprom_pins(g.pio_out);
        return;
    case kSmapBdMode: g.bd_mode = static_cast<std::uint8_t>(value); return;
    case kSmapIntrClr:
        g.intr_stat &= static_cast<std::uint16_t>(~value);
        update_irq();
        return;
    case kTxFifoCtrl:
        if (value & kFifoReset) {
            g.tx_wr = 0;
            g.tx_frames = 0;
        }
        g.tx_ctrl = static_cast<std::uint8_t>(value & kFifoDmaEnable);
        return;
    case kTxFifoWrPtr: g.tx_wr = value % kTxBufferSize; return;
    case kTxFifoSize: g.tx_size = static_cast<std::uint16_t>(value); return;
    case kTxFifoFrameInc: ++g.tx_frames; return;
    case kTxFifoData: push_tx32(value); return;
    case kRxFifoCtrl:
        if (value & kFifoReset) {
            g.rx_rd = g.rx_wr = 0;
            g.rx_frames = 0;
        }
        g.rx_ctrl = static_cast<std::uint8_t>(value & kFifoDmaEnable);
        return;
    case kRxFifoRdPtr: g.rx_rd = (value - kRxBufferBase) % kRxBufferSize; return;
    case kRxFifoSize: g.rx_size = static_cast<std::uint16_t>(value); return;
    case kRxFifoFrameDec:
        if (g.rx_frames) --g.rx_frames;
        return;
    default: break;
    }
    if (offset < 0x100) {
        if (size == 1) {
            std::uint16_t &cell = g.spd[offset / 2];
            cell = (offset & 1u) ? static_cast<std::uint16_t>((cell & 0x00FFu) | (value << 8))
                                 : static_cast<std::uint16_t>((cell & 0xFF00u) | (value & 0xFFu));
        } else {
            g.spd[offset / 2] = static_cast<std::uint16_t>(value);
        }
    }
}

} // namespace

bool enabled() { return network_enabled(); }

bool owns(std::uint32_t p) {
    if (!network_enabled()) return false;
    const bool mine = (p >= kDev9Base && p < kDev9End) || (p >= kSpeedBase && p < kSpeedEnd);
    if (mine && !g_poll_scheduled) {
        g_poll_scheduled = true;
        iop::kernel::schedule(iop::kernel::now() + iop::kernel::usec_to_cycles(500), poll_socket);
    }
    return mine;
}

// GT4_NET_TRACE=1 logs the first register accesses (diagnosis of a driver that stops early).
bool trace_enabled() {
    static const bool enabled = [] {
        const char *value = std::getenv("GT4_NET_TRACE");
        return value && *value && *value != '0';
    }();
    return enabled;
}

bool trace_access() {
    static unsigned count = 0;
    return trace_enabled() && count++ < 20000u;
}

std::uint32_t read_register(std::uint32_t p, unsigned size);

std::uint32_t read(std::uint32_t p, unsigned size) {
    const std::uint32_t value = read_register(p, size);
    if (trace_access()) log("rd%u %08X -> %08X", size * 8, p, value);
    return value;
}

std::uint32_t read_register(std::uint32_t p, unsigned size) {
    if (p >= kDev9Base && p < kDev9End) {
        const unsigned reg = (p - kDev9Base) / 2;
        if (reg == 7) return 0x32; // DEV9_R_REV: CXD9611, expansion bay
        if (reg == 1) return g.dev9[1] & ~1u; // DEV9_R_1462 bit 0 clear: a device is present
        return g.dev9[reg];
    }
    return read_speed(p - kSpeedBase, size);
}

void write(std::uint32_t p, std::uint32_t value, unsigned size) {
    if (trace_access()) log("wr%u %08X <- %08X", size * 8, p, value);
    if (p >= kDev9Base && p < kDev9End) {
        g.dev9[(p - kDev9Base) / 2] = static_cast<std::uint16_t>(value);
        return;
    }
    write_speed(p - kSpeedBase, value, size);
}

void dma(std::uint32_t madr, std::uint32_t words, bool to_device) {
    if (to_device && (g.tx_ctrl & kFifoDmaEnable)) {
        for (std::uint32_t i = 0; i < words; ++i) push_tx32(iop::read32(madr + i * 4));
        g.tx_ctrl &= static_cast<std::uint8_t>(~kFifoDmaEnable);
    } else if (!to_device && (g.rx_ctrl & kFifoDmaEnable)) {
        for (std::uint32_t i = 0; i < words; ++i) iop::write32(madr + i * 4, pop_rx32());
        g.rx_ctrl &= static_cast<std::uint8_t>(~kFifoDmaEnable);
    } else {
        log("DMA of %u words %s with no FIFO enabled", words, to_device ? "to the adaptor" : "from the adaptor");
    }
}

void reset() {
    if (!network_enabled()) return;
    // The trace also turns on the IOP module and SIF command traces (modules, threads, RPC binds and calls).
    if (trace_enabled()) {
        ps2::g_options.trace_iop_modules = true;
        iop::set_trace(true, false);
        // GT4_NET_TRACE=2 also logs each IOP-to-EE SIF DMA (the network library's records), not every HLE call.
        if (std::atoi(std::getenv("GT4_NET_TRACE")) >= 2) ps2::g_options.trace_iop_hle = true;
    }
    g = State{};
    g_local_frames.clear();
    make_mac();
    phy_reset();
    for (unsigned i = 0; i < kBdCount; ++i) set_bd(g.rx_bd, i, Bd{kBdRxEmpty, 0, 0, 0});
    open_socket();
    // The IOP kernel clears its event queue when it boots (after this reset): the poll starts at the first access.
    g_poll_scheduled = false;
}

} // namespace gt4::dev9
