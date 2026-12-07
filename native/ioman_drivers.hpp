#pragma once

// Fork (online): IOMAN AddDrv and calls on device drivers registered by the game's own IOP modules (see the .cpp).

namespace gt4::ioman_drivers {

// Registers the driver-aware IOMAN entries over the donor's (called at the end of the donor install_io).
void install();

}
