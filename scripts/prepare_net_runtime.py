"""Fork (online): make the network runtime capsule from the frozen donor.

usage: prepare_net_runtime.py <assets root> <fresh output dir> [<Spec II performance capsule dir>]

It also writes sif.cpp: the FILEIO devctl DDIOC_MODEL on "dev9x:" answers 1 (expansion bay) while the LAN is on, and
LOADFILE reports every module it loads to native/iop_modules.cpp (modload's ModuleStatus with the module's .iopmod name
and version). With the Spec II capsule it is derived from that capsule's sif.cpp (CMake uses it in place of the
capsule's); without it (GT4 v2.00, whose performance capsule has no sif.cpp) from the donor's iop/sif.cpp (CMake uses it
in place of the donor's).

Writes derived copies of the donor's iop/hw.cpp (the DEV9/SPEED/SMAP window and DEV9 DMA go to native/dev9.cpp) and
iop/io.cpp (IOMAN driver registration, native/ioman_drivers.cpp), plus runtime.json pinning both. CMake takes the dir
through GT4_NET_RUNTIME_SOURCE.
"""

import hashlib
import json
import pathlib
import sys

DONOR_REVISION = "1b4808793a12c45125262fd2d5f50a9ec9f7c020"

HW_EDITS = [
    ('#include "spu2.hpp"\n', '#include "spu2.hpp"\n#include "dev9.hpp"\n'),
    (
        "std::uint32_t read(std::uint32_t a, unsigned size) {\n",
        "std::uint32_t read(std::uint32_t a, unsigned size) {\n"
        "    if (gt4::dev9::owns(a)) return gt4::dev9::read(a, size);\n",
    ),
    (
        "void write(std::uint32_t a, std::uint32_t v, unsigned size) {\n",
        "void write(std::uint32_t a, std::uint32_t v, unsigned size) {\n"
        "    if (gt4::dev9::owns(a)) { gt4::dev9::write(a, v, size); return; }\n",
    ),
    (
        '    std::fprintf(stderr, "[iop-dma] channel %u start',
        "    if (ch == 8) {\n"
        "        gt4::dev9::dma(d.madr, words, (d.chcr & 1u) != 0);\n"
        "        dma_done(ch);\n"
        "        return;\n"
        "    }\n"
        '    std::fprintf(stderr, "[iop-dma] channel %u start',
    ),
    ("    sio2::reset();\n", "    sio2::reset();\n    gt4::dev9::reset();\n"),
]

IO_EDITS = [
    ('#include "kernel.hpp"\n', '#include "kernel.hpp"\n#include "ioman_drivers.hpp"\n'),
    (
        '        def("ioman", i, "ioman", [](Cpu &c) { c.r[2] = static_cast<std::uint32_t>(-1); });\n',
        '        def("ioman", i, "ioman", [](Cpu &c) { c.r[2] = static_cast<std::uint32_t>(-1); });\n'
        "    gt4::ioman_drivers::install();\n",
    ),
]


# The EE asks the DEV9 driver its model (devctl "dev9x:" DDIOC_MODEL, 0x4401) through the native FILEIO server, which
# answered 0 (PCMCIA). The virtual adaptor is an expansion bay one (R_REV 0x3X), so with the LAN on the answer is 1, as
# the driver's own; with the LAN off there is no adaptor and the answer stays 0.
SIF_EDITS = [
    (
        "        if (cmd == 0x4322u) store<std::uint32_t>(g_ram + out, 0x0Au);\n",
        "        if (cmd == 0x4401u && device.rfind(\"dev9x\", 0) == 0 && gt4::dev9::enabled()) result = 1u;"
        "  // fork: DDIOC_MODEL, expansion bay\n"
        "        else if (cmd == 0x4322u) store<std::uint32_t>(g_ram + out, 0x0Au);\n",
    ),
    (
        '#include "iop/sif.hpp"\n',
        '#include "iop/sif.hpp"\n'
        '#include "dev9.hpp"  // fork\n',
    ),
    # LOADFILE reports each module to native/iop_modules.cpp: modload's ModuleStatus needs its .iopmod name and version
    # (SMAP checks "dev9" 2.4 or later and unloads itself otherwise).
    (
        '#include "iop/sif.hpp"\n',
        '#include "iop/sif.hpp"\n'
        '#include "iop_modules.hpp"  // fork\n',
    ),
    (
        "            const std::int32_t id = iop::load_module(path, margs, [ret](int module, int result) {\n",
        "            const std::int32_t id = iop::load_module(path, margs, [ret](int module, int result) {\n"
        "                gt4::iop_modules::started(module, result);  // fork\n",
    ),
    (
        "            });\n"
        "            if (id < 0) {\n",
        "            });\n"
        "            gt4::iop_modules::loaded_from_path(id, path);  // fork\n"
        "            if (id < 0) {\n",
    ),
    (
        "            const std::int32_t id = size ? iop::load_module_buffer(std::vector<std::uint8_t>(elf, elf + size),"
        " \"buffer\", margs, [ret](int module, int result) {\n",
        "            const std::vector<std::uint8_t> image(elf, elf + size);  // fork\n"
        "            const std::int32_t id = size ? iop::load_module_buffer(image, \"buffer\", margs,"
        " [ret](int module, int result) {\n"
        "                gt4::iop_modules::started(module, result);  // fork\n",
    ),
    (
        "            }) : -1;\n",
        "            }) : -1;\n"
        "            gt4::iop_modules::loaded_from_image(id, image);  // fork\n",
    ),
]


def derive(text: str, edits, name: str) -> str:
    newline = "\r\n" if "\r\n" in text else "\n"  # the donor checkout has CRLF files
    for old, new in edits:
        old, new = old.replace("\n", newline), new.replace("\n", newline)
        if text.count(old) != 1:
            raise SystemExit(f"{name}: expected exactly one match for {old!r}")
        text = text.replace(old, new)
    return text


def sha256(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def main() -> None:
    if len(sys.argv) not in (3, 4):
        raise SystemExit(__doc__)
    root = pathlib.Path(sys.argv[1])
    out = pathlib.Path(sys.argv[2])
    spec2_capsule = pathlib.Path(sys.argv[3]) if len(sys.argv) == 4 else None
    if out.exists() and any(out.iterdir()):
        raise SystemExit(f"{out} is not empty")
    out.mkdir(parents=True, exist_ok=True)
    donor = root / "private" / "references" / "ps2-web-recomp" / "runtime" / "src" / "iop"
    manifest = {"donor_revision": DONOR_REVISION, "donor_sha256": {}}
    for name, edits in (("hw", HW_EDITS), ("io", IO_EDITS)):
        source = (donor / f"{name}.cpp").read_bytes()
        derived = derive(source.decode("utf-8"), edits, f"{name}.cpp").encode("utf-8")
        (out / f"{name}.cpp").write_bytes(derived)
        manifest["donor_sha256"][f"iop/{name}.cpp"] = sha256(source)
        manifest[f"{name}_sha256"] = sha256(derived)
    if spec2_capsule is not None:
        # sif.cpp comes from the Spec II performance capsule (it already carries the IOP reboot rule), not the donor.
        source = (spec2_capsule / "sif.cpp").read_bytes()
        edits = SIF_EDITS
        manifest["sif_base"] = "performance capsule"
    else:
        # The donor's sif.cpp includes its own header as "sif.hpp" (the capsule's copy says "iop/sif.hpp").
        source = (donor / "sif.cpp").read_bytes()
        edits = [(old.replace('"iop/sif.hpp"', '"sif.hpp"'), new.replace('"iop/sif.hpp"', '"sif.hpp"'))
                 for old, new in SIF_EDITS]
        manifest["sif_base"] = "donor"
        manifest["donor_sha256"]["iop/sif.cpp"] = sha256(source)
    derived = derive(source.decode("utf-8"), edits, "sif.cpp").encode("utf-8")
    (out / "sif.cpp").write_bytes(derived)
    manifest["sif_base_sha256"] = sha256(source)
    manifest["sif_sha256"] = sha256(derived)
    (out / "runtime.json").write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")
    print(f"network capsule written to {out}")


if __name__ == "__main__":
    main()
