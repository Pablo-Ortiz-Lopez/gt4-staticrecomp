# Fork: rebuilding the game executables from your own disc

The upstream build reads pinned inputs from `private/` that only the maintainer has. This recipe rebuilds every one of
them from the player's own discs and public sources, so a fork can build Spec II 1.10 and GT4 v2.00 executables. It adds
no game data to the repository: the scripts read the disc and write into the ignored `private/` folder. It is kept in
the fork only (the maintainer builds from the pinned inputs).

What it changes in the build: `GT4_FORK_PORT_MAIN_SHA256` in `native/CMakeLists.txt`, the hash of a `main.cpp` of the
slice200 port rebuilt by hand (empty: the pinned one, nothing changes).

## Spec II 1.10

Everything below comes from the Spec II ISO (only `SCUS_974.36` is read; a disc with other music works when that file is
the pinned one, sha256 `db08421b...`) and public sources. Assets root = this checkout (`private/` is ignored).

| Piece | How | Matches the upstream pin |
|---|---|---|
| donor `private/references/ps2-web-recomp` | `git clone https://github.com/snuri00/ps2-web-recomp`, checkout `1b480879...` | yes |
| `private/tooling-venv` | `python -m venv`, `pip install -r scripts/requirements.txt` | n/a |
| `private/slice272-spec2-elf` | extract `SCUS_974.36`, `scripts/spec2_elf_patch.py --elf <it> --output ...` | yes, `36f60b1a...` |
| `private/slice276-spec2-iop-runtime` | `scripts/prepare_perf_runtime.py ... --mtvu --gs-stream --frame-cost --vu0-aot --spec2-iop` | yes, receipt `972adaa9...` |
| `private/slice277-license-guard-runtime` | `scripts/prepare_license_guard.py ... --display-aspect --frame-counters` | yes, receipt `103605aa...` |
| `private/slice365-ipu-fast-runtime` | `scripts/prepare_ipu_fast.py` | yes, receipt `80da60bc...` |
| `private/slice396-spu2-runtime` | `scripts/prepare_spu2_runtime.py` | yes, receipt `554308af...` |
| `private/slice200-memcard-runtime` | `scripts/prepare_memcard_flush.py` | yes, `sio2.cpp` `8e3bf667...` |
| `private/slice200-port` | `scripts/prepare_external_vulkan.py --gs-stream-hooks`, then the two slice200 `main.cpp` additions of docs/BUILD.md (slice200: `--portable-check`, headless exit flush) | `gpu.cpp`, `gpu.hpp`, `gs.cpp` yes; `main.cpp` rebuilt by hand (`-DGT4_FORK_PORT_MAIN_SHA256`) |
| `private/slice153-pacing-shaders` | `tools/wgsl_spirv` (naga 30) on the donor `runtime/src/gs/gpu/gs.wgsl` | yes, all nine |
| `private/slice155-vu1-image/vu1_image.bin` | the encrypted VU1 blob of the Spec II ELF (file offset `0x59C110`, identical to v2.00) decrypted as `scripts/vu1_image.py`, plus the 16 zero tail bytes of `docs/inputs/slice155-vu1-image.json` | yes, `9e5bc860...` |
| `private/slice390-spec2-vu0-image/vu0_image.bin` | the VU0 upload of `docs/inputs/spec2-vu.json` padded to 4096 bytes | yes, `e5ea672f...` |
| `private/slice397-vu1-gen`, `private/slice394-spec2-vu0-gen` | `gt4_vu_recomp` (built alone, `tools/fork/vurecomp`) with the docs/BUILD.md TASK-134 arguments | yes, manifests `09d0efa4...`, `2eb28373...` |
| translator `eerecomp.exe` | `tools/ee_producer` (`GT4_BUILD_TRANSLATOR=ON`), clang-cl 23.1.2 | no: 0.05% fewer entries unseeded |
| `private/slice278-spec2-ee-producer/entry-seeds.txt` | `scripts/spec2_entry_seeds.py --generated <unseeded translation>` | no (1,329 seeds, pin 1,299: the 30 the local translator misses) |
| seeded translation | `eerecomp <derived ELF> --entries <seeds>` | entries equal (153,474), 33 rejected seeds as pinned; 26 more functions |
| `private/slice405-spec2-aspect-producer` | `tools/fork/spec2_aspect_fork.py` (TASK-166 with the local translator; same checks) | patched ELF yes `ef808768...`; only `unit_0031`, `unit_003A` change |
| `private/slice408-ee-spec2/spec2-units-rc14b` | `scripts/camera360_units.py spec2` | the six hooked units are the pinned ones |
| EE library | `tools/ee_producer` (`GT4_BUILD_TRANSLATOR=OFF`, `GT4_FAST_HEADERS=ON`, `/clang:-msse4.1`), no PGO | own hash (`-DGT4_EE_LIBRARY`, `-DGT4_EE_LIBRARY_SHA256`) |

Not rebuilt: the VU1 corpus (`private/slice155-vu1-full-corpus`, tests only) and the PGO profile (the build is a plain
Release build, a little heavier on the processor than the published one).

Configure and build the game: `tools/fork/configure-spec2.cmd <build dir> <ps2game.lib> <its sha256> <port main.cpp sha256>`
in a VS 2022 x64 environment with LLVM, CMake and Ninja on PATH, then `ninja -C <build dir> gt4vulkan-spec2.exe`. The VS 2019 Windows
SDK (10.0.19041) does not compile `native/achievements_overlay.cpp` (GDI+ needs `min`/`max`); use SDK 10.0.26100.

## GT4 v2.00

- Translated ELF: `scripts/ee_producer.py prepare --core <CORE.GT4 of the disc>`, then
  `tools/fork/v200_aspect_fork.py <eerecomp> <ELF> private/fork-v200-aspect-producer` (the aspect patch table and the
  slice208 seeds: 138,813 entries, as pinned).
- VU0 image and table (`private/slice160-vu0-image`, `private/slice394-v200-vu0-gen`) and the performance capsule
  `private/slice262-frame-cost-runtime` (`--mtvu --gs-stream --frame-cost --vu0-aot`), rebuilt from the disc and matching
  their pins. The license guard is the Spec II one (`private/slice277-license-guard-runtime`): the slice262 guard pin is
  an older overlay.
- Configure: `tools/fork/configure-v200.cmd <build dir> <ps2game.lib> <its sha256> <port main.cpp sha256>`, then
  `ninja -C <build dir> gt4vulkan.exe`.

## Features with their own capsules

Both configure scripts use the pinned memory card capsule and no network. Extra `-D` options go in `GT4_FORK_EXTRA`,
for example Spec II with split screen and LAN (GT4 v2.00: `fork-v200-net-runtime`):

```
set GT4_FORK_EXTRA=-DGT4_MEMCARD_RUNTIME_SOURCE=<assets>/private/fork-memcard-2pad-runtime -DGT4_NET_RUNTIME_SOURCE=<assets>/private/fork-net5-runtime
```

(`docs/fork/SPLIT-SCREEN.md` and `docs/fork/LAN.md` say how each capsule and the LAN EE library are made.)
