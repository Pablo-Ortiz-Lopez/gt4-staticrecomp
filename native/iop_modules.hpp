#pragma once

// Fork (online): what IOP modules see of each other through modload (ReferModuleStatus, SearchModuleByName), in the
// layout of Sony's ModuleStatus. The donor reports the file name and puts the module id where the version belongs, so a
// driver that checks another module's name and version (SMAP looks for "dev9" 2.4 or later) gives up and unloads.

#include <cstdint>
#include <string>
#include <vector>

namespace gt4::iop_modules {

// The SIF LOADFILE server reports each module it loads: from a disc path or from an image in IOP memory.
void loaded_from_path(int id, const std::string &path);
void loaded_from_image(int id, const std::vector<std::uint8_t> &image);
// module_start returned: result & 3 == 0 keeps the module resident, 1 unloads it.
void started(int id, int result);

// Registers the modload entries over the donor's (called at the end of the donor install_io, after its libraries).
void install();

struct ModuleInfo {
    std::string name;            // the .iopmod name ("dev9", "INET_SMAP_driver"); empty when unknown
    std::uint16_t version = 0;   // the .iopmod version (0x0208 = 2.8)
    std::uint32_t text_size = 0, data_size = 0, bss_size = 0;
};
// Reads the .iopmod segment of an IRX image; false when the image has none.
bool read_iopmod(const std::vector<std::uint8_t> &image, ModuleInfo &out);

}
