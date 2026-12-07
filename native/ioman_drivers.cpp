// Fork (online): IOMAN device drivers registered by the game's own IOP modules.
//
// The donor IOMAN is native HLE that knows cdrom0: and rom0: only; its AddDrv returned -1, so DEV9.IRX (which registers
// "dev9x" last) unloaded itself, and NETCNF.IRX could not reach the memory card through MCMAN's "mc" device. Here AddDrv
// records the guest iop_device_t, and IOMAN calls on such a device jump into the guest driver's own function on the
// calling thread (so the driver may block as on hardware). A small return stub maps the results that IOMAN itself owns
// (the file descriptor of open/dopen) and frees the iop_file_t. Every other device keeps the donor's native path.

#include "ioman_drivers.hpp"

#include "iop_modules.hpp"

#include "io.hpp"
#include "iop.hpp"
#include "kernel.hpp"

#include <cctype>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <functional>
#include <map>
#include <string>
#include <vector>

namespace gt4::ioman_drivers {

namespace {

using ps2::iop::Cpu;
namespace iop = ps2::iop;
namespace kernel = ps2::iop::kernel;

// iop_device_ops_t slots: ioman v1, then the extended ones of a driver whose type has kExtendedOps (iomanX layout).
enum Op : std::uint32_t {
    kInit = 0, kDeinit, kFormat, kOpen, kClose, kRead, kWrite, kLseek, kIoctl, kRemove, kMkdir, kRmdir, kDopen,
    kDclose, kDread, kGetstat, kChstat, kRename, kChdir, kSync, kMount, kUmount, kLseek64, kDevctl
};
constexpr std::uint32_t kExtendedOps = 0x10000000u; // iop_device_t.type: IOP_DT_FSEXT

constexpr int kFirstGuestFd = 64;
constexpr int kLastGuestFd = 127;
constexpr std::uint32_t kNoDevice = static_cast<std::uint32_t>(-19); // -ENODEV
constexpr std::uint32_t kBadFd = static_cast<std::uint32_t>(-9);     // -EBADF
constexpr std::uint32_t kTooMany = static_cast<std::uint32_t>(-24);  // -EMFILE
constexpr std::uint32_t kNotSupported = static_cast<std::uint32_t>(-48); // -ENOTSUP

struct OpenFile {
    std::uint32_t file = 0;   // guest iop_file_t
    std::uint32_t device = 0; // guest iop_device_t
};

enum class After { kOpen, kFree, kAddDrv };
struct Pending {
    std::uint32_t ra = 0;
    Op op = kInit;
    After after = After::kFree;
    int fd = -1;
    std::uint32_t file = 0;
    std::uint32_t caller_sp = 0; // set when the call moved the stack for arguments past the fourth
};

std::map<std::string, std::uint32_t> g_drivers; // lower-case name -> iop_device_t
std::map<int, OpenFile> g_files;
std::map<int, Pending> g_pending; // per guest thread
std::uint32_t g_return_stub = 0;
const bool g_trace = std::getenv("GT4_NET_TRACE") != nullptr;
const char *const kOpNames[] = {"init", "deinit", "format", "open", "close", "read", "write", "lseek", "ioctl", "remove",
                                "mkdir", "rmdir", "dopen", "dclose", "dread", "getstat", "chstat", "rename",
                                "chdir", "sync", "mount", "umount", "lseek64", "devctl"};

std::uint32_t arg(const Cpu &c, int i) {
    return i < 4 ? c.r[4 + i] : iop::read32(c.r[29] + 16u + static_cast<std::uint32_t>(i - 4) * 4u);
}

int thread_id() {
    const kernel::Thread *t = kernel::current();
    return t ? t->id : 0;
}

std::uint32_t op_function(std::uint32_t device, Op op) {
    const std::uint32_t ops = iop::read32(device + 16);
    return iop::read32(ops + 4u * op);
}

// Path "mc0:/BWNETCNF/x": device "mc", unit 0, rest after the colon.
struct Path {
    std::string device;
    std::uint32_t unit = 0;
    std::uint32_t rest = 0; // guest address of the text after ':'
};

bool split(std::uint32_t path_address, Path &out) {
    const std::string path = iop::ram_string(path_address);
    const auto colon = path.find(':');
    if (colon == std::string::npos) return false;
    std::string name = path.substr(0, colon);
    std::string digits;
    while (!name.empty() && std::isdigit(static_cast<unsigned char>(name.back()))) {
        digits.insert(digits.begin(), name.back());
        name.pop_back();
    }
    for (char &ch : name) ch = static_cast<char>(std::tolower(static_cast<unsigned char>(ch)));
    out.device = name;
    out.unit = digits.empty() ? 0u : static_cast<std::uint32_t>(std::stoul(digits));
    out.rest = path_address + static_cast<std::uint32_t>(colon) + 1u;
    return true;
}

std::uint32_t guest_device(std::uint32_t path_address, Path &path) {
    if (!split(path_address, path)) return 0;
    const auto it = g_drivers.find(path.device);
    return it == g_drivers.end() ? 0u : it->second;
}

std::uint32_t new_file(std::uint32_t device, std::uint32_t unit, std::uint32_t mode) {
    const std::uint32_t file = kernel::alloc(16);
    if (!file) return 0;
    iop::write32(file + 0, mode);
    iop::write32(file + 4, unit);
    iop::write32(file + 8, device);
    iop::write32(file + 12, 0);
    return file;
}

int free_fd() {
    for (int fd = kFirstGuestFd; fd <= kLastGuestFd; ++fd)
        if (!g_files.count(fd)) return fd;
    return -1;
}

// Continue in the guest driver function on this thread; it returns to `ra`.
void jump(Cpu &c, std::uint32_t function, std::uint32_t ra, std::uint32_t a0, std::uint32_t a1 = 0, std::uint32_t a2 = 0,
          std::uint32_t a3 = 0) {
    c.r[4] = a0;
    c.r[5] = a1;
    c.r[6] = a2;
    c.r[7] = a3;
    c.r[31] = ra;
    c.pc = function;
    c.npc = function + 4;
}

void jump_then(Cpu &c, std::uint32_t function, Pending pending, std::uint32_t a0, std::uint32_t a1 = 0,
               std::uint32_t a2 = 0, std::uint32_t a3 = 0) {
    pending.ra = c.r[31];
    if (g_trace) std::fprintf(stderr, "[ioman] guest %s a1=%08X a2=%08X\n", kOpNames[pending.op], a1, a2);
    g_pending[thread_id()] = pending;
    jump(c, function, g_return_stub, a0, a1, a2, a3);
}

void returned(Cpu &c) {
    const auto it = g_pending.find(thread_id());
    if (it == g_pending.end()) {
        kernel::fault("ioman driver return without a pending call");
        return;
    }
    const Pending p = it->second;
    g_pending.erase(it);
    const auto result = static_cast<std::int32_t>(c.r[2]);
    if (g_trace) std::fprintf(stderr, "[ioman] guest %s -> %d\n", kOpNames[p.op], result);
    if (p.caller_sp) c.r[29] = p.caller_sp;
    switch (p.after) {
    case After::kOpen:
        if (result < 0) {
            g_files.erase(p.fd);
            kernel::free(p.file);
        } else {
            c.r[2] = static_cast<std::uint32_t>(p.fd);
        }
        break;
    case After::kFree:
        if (p.file) kernel::free(p.file);
        break;
    case After::kAddDrv:
        c.r[2] = result < 0 ? static_cast<std::uint32_t>(-1) : 0u;
        break;
    }
    c.pc = p.ra;
    c.npc = p.ra + 4;
}

void def(std::uint32_t index, const char *name, std::function<void(Cpu &)> body) {
    iop::register_hle("ioman", index, [name, body = std::move(body)](Cpu &c) {
        (void)name;
        body(c);
    });
}

bool has_extended_ops(std::uint32_t device) { return (iop::read32(device + 4) & kExtendedOps) != 0; }

// open / dopen
void open_on_guest(Cpu &c, Op op, std::uint32_t device, const Path &path, std::uint32_t flags) {
    const int fd = free_fd();
    if (fd < 0) {
        c.r[2] = kTooMany;
        return;
    }
    const std::uint32_t file = new_file(device, path.unit, flags);
    if (!file) {
        c.r[2] = kTooMany;
        return;
    }
    g_files[fd] = OpenFile{file, device};
    if (g_trace) std::fprintf(stderr, "[ioman] %s \"%s\"\n", kOpNames[op], iop::ram_string(path.rest).c_str());
    jump_then(c, op_function(device, op), Pending{0, op, After::kOpen, fd, file}, file, path.rest, flags, 0);
}

// Path operations that take a temporary iop_file_t: remove, mkdir, rmdir, getstat, chstat.
void path_op(Cpu &c, Op op, std::uint32_t device, const Path &path, std::uint32_t a2, std::uint32_t a3) {
    const std::uint32_t file = new_file(device, path.unit, 0);
    if (!file) {
        c.r[2] = kTooMany;
        return;
    }
    if (g_trace) std::fprintf(stderr, "[ioman] %s \"%s\"\n", kOpNames[op], iop::ram_string(path.rest).c_str());
    jump_then(c, op_function(device, op), Pending{0, op, After::kFree, -1, file}, file, path.rest, a2, a3);
}

const OpenFile *guest_file(int fd) {
    const auto it = g_files.find(fd);
    return it == g_files.end() ? nullptr : &it->second;
}

} // namespace

void install() {
    gt4::iop_modules::install(); // modload's ModuleStatus; installed here, after the donor's libraries, like IOMAN
    g_drivers.clear();
    g_files.clear();
    g_pending.clear();
    g_return_stub = kernel::hle_stub([](Cpu &c) { returned(c); });

    def(4, "open", [](Cpu &c) {
        Path path;
        if (const std::uint32_t device = guest_device(arg(c, 0), path)) {
            open_on_guest(c, kOpen, device, path, arg(c, 1));
            return;
        }
        c.r[2] = static_cast<std::uint32_t>(iop::io::open(iop::ram_string(arg(c, 0)), arg(c, 1)));
    });
    def(5, "close", [](Cpu &c) {
        const int fd = static_cast<int>(arg(c, 0));
        if (const OpenFile *f = guest_file(fd)) {
            const OpenFile copy = *f;
            g_files.erase(fd);
            jump_then(c, op_function(copy.device, kClose), Pending{0, kClose, After::kFree, -1, copy.file}, copy.file);
            return;
        }
        c.r[2] = static_cast<std::uint32_t>(iop::io::close(fd));
    });
    def(6, "read", [](Cpu &c) {
        if (const OpenFile *f = guest_file(static_cast<int>(arg(c, 0)))) {
            jump(c, op_function(f->device, kRead), c.r[31], f->file, arg(c, 1), arg(c, 2));
            return;
        }
        std::vector<std::uint8_t> buffer(arg(c, 2));
        const int n = iop::io::read(static_cast<int>(arg(c, 0)), buffer.data(), arg(c, 2));
        for (int i = 0; i < n; ++i) iop::write8(arg(c, 1) + static_cast<std::uint32_t>(i), buffer[static_cast<std::size_t>(i)]);
        c.r[2] = static_cast<std::uint32_t>(n);
    });
    def(7, "write", [](Cpu &c) {
        if (const OpenFile *f = guest_file(static_cast<int>(arg(c, 0)))) {
            jump(c, op_function(f->device, kWrite), c.r[31], f->file, arg(c, 1), arg(c, 2));
            return;
        }
        if (arg(c, 0) == 1 || arg(c, 0) == 2)
            std::fprintf(stderr, "[iop-tty] %s", iop::ram_string(arg(c, 1), arg(c, 2)).c_str());
        c.r[2] = static_cast<std::uint32_t>(iop::io::write(static_cast<int>(arg(c, 0)), nullptr, arg(c, 2)));
    });
    def(8, "lseek", [](Cpu &c) {
        if (const OpenFile *f = guest_file(static_cast<int>(arg(c, 0)))) {
            jump(c, op_function(f->device, kLseek), c.r[31], f->file, arg(c, 1), arg(c, 2));
            return;
        }
        c.r[2] = static_cast<std::uint32_t>(
            iop::io::seek(static_cast<int>(arg(c, 0)), static_cast<std::int32_t>(arg(c, 1)), static_cast<int>(arg(c, 2))));
    });
    def(9, "ioctl", [](Cpu &c) {
        if (const OpenFile *f = guest_file(static_cast<int>(arg(c, 0)))) {
            jump(c, op_function(f->device, kIoctl), c.r[31], f->file, arg(c, 1), arg(c, 2));
            return;
        }
        c.r[2] = static_cast<std::uint32_t>(-1);
    });
    const auto path_def = [](std::uint32_t index, const char *name, Op op) {
        def(index, name, [op](Cpu &c) {
            Path path;
            if (const std::uint32_t device = guest_device(arg(c, 0), path)) {
                path_op(c, op, device, path, arg(c, 1), arg(c, 2));
                return;
            }
            c.r[2] = kNoDevice;
        });
    };
    path_def(10, "remove", kRemove);
    path_def(11, "mkdir", kMkdir);
    path_def(12, "rmdir", kRmdir);
    def(13, "dopen", [](Cpu &c) {
        Path path;
        if (const std::uint32_t device = guest_device(arg(c, 0), path)) {
            open_on_guest(c, kDopen, device, path, 0);
            return;
        }
        c.r[2] = kNoDevice;
    });
    def(14, "dclose", [](Cpu &c) {
        const int fd = static_cast<int>(arg(c, 0));
        if (const OpenFile *f = guest_file(fd)) {
            const OpenFile copy = *f;
            g_files.erase(fd);
            jump_then(c, op_function(copy.device, kDclose), Pending{0, kDclose, After::kFree, -1, copy.file}, copy.file);
            return;
        }
        c.r[2] = kBadFd;
    });
    def(15, "dread", [](Cpu &c) {
        if (const OpenFile *f = guest_file(static_cast<int>(arg(c, 0)))) {
            jump(c, op_function(f->device, kDread), c.r[31], f->file, arg(c, 1));
            return;
        }
        c.r[2] = kBadFd;
    });
    def(16, "getstat", [](Cpu &c) {
        Path path;
        if (const std::uint32_t device = guest_device(arg(c, 0), path)) {
            path_op(c, kGetstat, device, path, arg(c, 1), 0);
            return;
        }
        std::uint32_t mode = 0, size = 0;
        if (!iop::io::stat(iop::ram_string(arg(c, 0)), mode, size)) {
            c.r[2] = static_cast<std::uint32_t>(-2);
            return;
        }
        const std::uint32_t p = arg(c, 1);
        std::memset(iop::ram_ptr(p), 0, 40);
        iop::write32(p, mode);
        iop::write32(p + 8, size);
        c.r[2] = 0;
    });
    def(17, "chstat", [](Cpu &c) {
        Path path;
        if (const std::uint32_t device = guest_device(arg(c, 0), path)) {
            path_op(c, kChstat, device, path, arg(c, 1), arg(c, 2));
            return;
        }
        c.r[2] = kNoDevice;
    });
    // The ioman 1.04 extras NETCNF imports (iomanX numbering): rename, sync and devctl. Only a driver with extended
    // ops has them; the donor answered -1 to all three, which NETCNF read as a memory card without free space.
    def(25, "rename", [](Cpu &c) {
        Path path, target;
        const std::uint32_t device = guest_device(arg(c, 0), path);
        if (!device || !has_extended_ops(device)) {
            c.r[2] = device ? kNotSupported : kNoDevice;
            return;
        }
        // The new name may carry its own "mc0:" prefix; the driver wants the part after the colon.
        const std::uint32_t to = split(arg(c, 1), target) ? target.rest : arg(c, 1);
        path_op(c, kRename, device, path, to, 0);
    });
    def(27, "sync", [](Cpu &c) {
        Path path;
        const std::uint32_t device = guest_device(arg(c, 0), path);
        if (!device || !has_extended_ops(device)) {
            c.r[2] = device ? kNotSupported : kNoDevice;
            return;
        }
        path_op(c, kSync, device, path, arg(c, 1), 0);
    });
    def(31, "devctl", [](Cpu &c) { // devctl(name, cmd, arg, arglen, buf, buflen)
        Path path;
        const std::uint32_t device = guest_device(arg(c, 0), path);
        if (!device || !has_extended_ops(device)) {
            c.r[2] = device ? kNotSupported : kNoDevice;
            return;
        }
        const std::uint32_t file = new_file(device, path.unit, 0);
        if (!file) {
            c.r[2] = kTooMany;
            return;
        }
        // The driver takes (file, name, cmd, arg, arglen, buf, buflen): three stack arguments, in a fresh frame below
        // the caller's so its own argument area is left alone; the return stub puts the stack back.
        const std::uint32_t caller_sp = c.r[29];
        const std::uint32_t arglen = arg(c, 3), buf = arg(c, 4), buflen = arg(c, 5);
        c.r[29] = caller_sp - 32u;
        iop::write32(c.r[29] + 16u, arglen);
        iop::write32(c.r[29] + 20u, buf);
        iop::write32(c.r[29] + 24u, buflen);
        if (g_trace) std::fprintf(stderr, "[ioman] devctl \"%s\" cmd %08X\n", iop::ram_string(path.rest).c_str(), arg(c, 1));
        jump_then(c, op_function(device, kDevctl), Pending{0, kDevctl, After::kFree, -1, file, caller_sp}, file,
                  path.rest, arg(c, 1), arg(c, 2));
    });
    def(20, "AddDrv", [](Cpu &c) {
        const std::uint32_t device = arg(c, 0);
        std::string name = iop::ram_string(iop::read32(device));
        for (char &ch : name) ch = static_cast<char>(std::tolower(static_cast<unsigned char>(ch)));
        if (name.empty() || name == "cdrom" || name == "rom" || g_drivers.count(name)) {
            c.r[2] = static_cast<std::uint32_t>(-1);
            return;
        }
        g_drivers[name] = device;
        std::fprintf(stderr, "[ioman] driver \"%s\" (type %08X) added by the game's IOP modules\n", name.c_str(),
                     iop::read32(device + 4));
        jump_then(c, op_function(device, kInit), Pending{0, kInit, After::kAddDrv, -1, 0}, device);
    });
    def(21, "DelDrv", [](Cpu &c) {
        std::string name = iop::ram_string(arg(c, 0));
        for (char &ch : name) ch = static_cast<char>(std::tolower(static_cast<unsigned char>(ch)));
        c.r[2] = g_drivers.erase(name) ? 0u : static_cast<std::uint32_t>(-1);
    });
}

} // namespace gt4::ioman_drivers
