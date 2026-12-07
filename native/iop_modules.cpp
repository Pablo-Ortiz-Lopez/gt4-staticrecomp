// Fork (online): modload's view of the loaded IOP modules in Sony's ModuleStatus layout. See iop_modules.hpp.
// Layout (0x60 bytes) and state values from the ps2sdk modload/loadcore headers (AFL 2.0):
//   0x00 name[56], 0x38 u16 version, 0x3A u16 flags, 0x3C id, 0x40 entry, 0x44 gp, 0x48 text address,
//   0x4C text size, 0x50 data size, 0x54 bss size, 0x58 reserved[2].
// flags: low nibble 1 loaded, 2 starting, 3 resident; 0x10 removable.

#include "iop_modules.hpp"

#include "iop.hpp"
#include "kernel.hpp"

#include <algorithm>
#include <cctype>
#include <cstdio>
#include <cstring>
#include <map>

namespace ps2::iop::kernel {
// Donor cdvd.cpp (external linkage, no header): the bytes of a file on the disc, empty when it cannot be read.
std::vector<std::uint8_t> read_disc_file(const std::string &path);
}

namespace gt4::iop_modules {

namespace {

using ps2::iop::Cpu;

constexpr std::uint32_t kErrorUnknownModule = static_cast<std::uint32_t>(-202);
constexpr std::uint32_t kStatusSize = 0x60;
constexpr std::uint16_t kLoaded = 1, kStarting = 2, kResident = 3, kRemovable = 0x10;

struct Entry {
    ModuleInfo info;
    std::uint16_t flags = kLoaded;
};
std::map<int, Entry> g_entries;

std::uint32_t arg(const Cpu &c, int i) { return c.r[4 + i]; }

std::string lower(std::string text) {
    for (char &ch : text) ch = static_cast<char>(std::tolower(static_cast<unsigned char>(ch)));
    return text;
}

std::uint32_t u32(const std::vector<std::uint8_t> &d, std::size_t at) {
    if (at + 4 > d.size()) return 0;
    return static_cast<std::uint32_t>(d[at] | (d[at + 1] << 8) | (d[at + 2] << 16) | (std::uint32_t{d[at + 3]} << 24));
}
std::uint16_t u16(const std::vector<std::uint8_t> &d, std::size_t at) {
    if (at + 2 > d.size()) return 0;
    return static_cast<std::uint16_t>(d[at] | (d[at + 1] << 8));
}

void remember(int id, const std::vector<std::uint8_t> &image) {
    Entry entry;
    if (!read_iopmod(image, entry.info)) entry.info = {};
    entry.flags = kStarting;
    g_entries[id] = entry;
}

} // namespace

bool read_iopmod(const std::vector<std::uint8_t> &image, ModuleInfo &out) {
    if (image.size() < 52 || std::memcmp(image.data(), "\x7f" "ELF", 4) != 0) return false;
    const std::uint32_t phoff = u32(image, 28);
    const std::uint16_t phentsize = u16(image, 42), phnum = u16(image, 44);
    for (std::uint32_t i = 0; i < phnum; ++i) {
        const std::size_t ph = phoff + static_cast<std::size_t>(i) * phentsize;
        if (u32(image, ph) != 0x70000080u) continue;
        // .iopmod: module info address, entry, gp, text size, data size, bss size, u16 version, name.
        const std::size_t at = u32(image, ph + 4);
        if (at + 26 > image.size()) return false;
        out.text_size = u32(image, at + 12);
        out.data_size = u32(image, at + 16);
        out.bss_size = u32(image, at + 20);
        out.version = u16(image, at + 24);
        out.name.clear();
        for (std::size_t p = at + 26; p < image.size() && image[p] && out.name.size() < 55; ++p)
            out.name.push_back(static_cast<char>(image[p]));
        return true;
    }
    return false;
}

void loaded_from_path(int id, const std::string &path) {
    if (id < 0) return;
    std::string low = lower(path);
    std::vector<std::uint8_t> image;
    if (low.rfind("cdrom", 0) == 0) image = ps2::iop::kernel::read_disc_file(path);
    remember(id, image);
}

void loaded_from_image(int id, const std::vector<std::uint8_t> &image) {
    if (id >= 0) remember(id, image);
}

void started(int id, int result) {
    auto it = g_entries.find(id);
    if (it == g_entries.end()) return;
    const std::uint32_t kind = static_cast<std::uint32_t>(result) & 3u;
    if (kind == 1u) {
        g_entries.erase(it); // NO_RESIDENT_END: the module is gone
        return;
    }
    it->second.flags = static_cast<std::uint16_t>(kResident | (kind == 2u ? kRemovable : 0u));
}

void install() {
    g_entries.clear();
    ps2::iop::register_hle("modload", 17, [](Cpu &c) { // ReferModuleStatus(id, ModuleStatus *)
        const int id = static_cast<int>(arg(c, 0));
        const auto &modules = ps2::iop::kernel::modules();
        const auto it = modules.find(id);
        if (it == modules.end()) {
            c.r[2] = kErrorUnknownModule;
            return;
        }
        const auto &m = it->second;
        const auto known = g_entries.find(id);
        const ModuleInfo info = known != g_entries.end() ? known->second.info : ModuleInfo{};
        const std::string name = info.name.empty() ? m.name : info.name;
        const std::uint32_t p = arg(c, 1);
        std::memset(ps2::iop::ram_ptr(p), 0, kStatusSize);
        std::memcpy(ps2::iop::ram_ptr(p), name.c_str(), std::min<std::size_t>(name.size(), 55));
        const std::uint16_t flags = known != g_entries.end() ? known->second.flags : kResident;
        std::memcpy(ps2::iop::ram_ptr(p + 0x38), &info.version, 2);
        std::memcpy(ps2::iop::ram_ptr(p + 0x3A), &flags, 2);
        ps2::iop::write32(p + 0x3C, static_cast<std::uint32_t>(id));
        ps2::iop::write32(p + 0x40, m.entry);
        ps2::iop::write32(p + 0x44, m.gp);
        ps2::iop::write32(p + 0x48, m.base);
        ps2::iop::write32(p + 0x4C, info.text_size ? info.text_size : m.size);
        ps2::iop::write32(p + 0x50, info.data_size);
        ps2::iop::write32(p + 0x54, info.bss_size);
        c.r[2] = 0;
    });
    ps2::iop::register_hle("modload", 22, [](Cpu &c) { // SearchModuleByName(name)
        // The file name (the donor's rule) or the .iopmod name of a module that finished starting: a driver that
        // looks for its own name while it starts must not find itself.
        const std::string wanted = lower(ps2::iop::ram_string(arg(c, 0), 64));
        for (const auto &[id, m] : ps2::iop::kernel::modules()) {
            if (lower(m.name) == wanted) {
                c.r[2] = static_cast<std::uint32_t>(id);
                return;
            }
            const auto known = g_entries.find(id);
            if (known != g_entries.end() && (known->second.flags & 0xFu) == kResident &&
                lower(known->second.info.name) == wanted) {
                c.r[2] = static_cast<std::uint32_t>(id);
                return;
            }
        }
        c.r[2] = kErrorUnknownModule;
    });
}

}
