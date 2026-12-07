# Fork: LAN races between PCs (Spec II and GT4 v2.00)

GT4 v2.00 has an Arcade "Multi-LAN Race" mode for consoles with the Network Adaptor. Spec II 1.10 (the Online Public
Beta lineage) carries the same mode, but its retail build keeps the menu hidden. This fork gives both games a virtual PS2
Network Adaptor and lets PCs find each other without typing addresses. In Spec II it also shows the hidden menu without
changing the player's disc image and fixes two bugs of the beta that stopped a race from starting. GT4 v2.00 needs only
the IOP receive fix.

## Playing

1. Launcher > Settings > **LAN**: turn on **LAN races** on every PC.
2. Same network (one home): nothing else. The PCs find each other through the network's broadcast address.
3. Different homes: link the PCs with any private network (a VPN); none is preferred. No port has to be opened on any
   router.
   - [Tailscale](https://tailscale.com): the launcher can read it by itself. Sign in to the same tailnet on every PC
     (one account, or share the device); at Play the launcher gives the game the tailnet's online Windows and Linux PCs.
   - Any other (WireGuard, ZeroTier, Radmin VPN...): on every PC, add the other PCs' addresses on that network under
     **Other PCs** on the LAN tab (`10.0.0.2`, or `10.0.0.2:31801` for another port; kept in `lan-peers.json` next to
     `settings.toml`). The tab's **This PC** section lists this PC's addresses by network, to tell the others which one
     to add. A PC given by hand is accepted at any address, so a network outside the private ranges works too.
4. In the game, every console sets Options > LAN Settings (one Host, the number of players, a different Console Name),
   then Arcade > Multi-LAN Race, network configuration **GT4Recomp LAN** > Connect.

The launcher puts the GT4Recomp LAN network configuration on the card when the card has none
(`launcher/crates/gt4saves/src/netcnf.rs`): Sony's `BWNETCNF` folder (an index, a combination, the interface with DHCP
and the device, the last two stored encoded: every byte inverted and rotated left by one bit), written from text. A
configuration already on the card, the player's own or this one, is kept as it is, and the game save is not touched. The
game's icon files for that folder are left out: only the console's card browser shows them.

Windows Firewall may ask once, the first time the game opens its UDP port (31800); allow it on private networks.

The **LAN** tab (`launcher/crates/gt4l-tauri/ui/js/pages/lan-page.js`; commands `lan_status`, `lan_peer_add`,
`lan_peer_remove`) holds the switch and says how the PCs find each other: this PC's IPv4 addresses with the adapter of
each (`gt4l_platform::lan::local_addresses`), whether Tailscale is installed and running and the online PCs it lists,
and the PCs given by hand. At Play the game gets, as named PCs, those of `GT4_NET_PEERS` in the launcher's environment,
then those given by hand, then the tailnet's.

With the switch off the game has no adaptor at all, exactly as before: no socket, the DEV9 window is not answered and the
DEV9 driver reports "unknown dev9 hardware", as on a console without the adaptor.

## How it works

- **Adaptor** (`native/dev9.cpp`, written from the ps2sdk register headers): DEV9 expansion bay, SPEED and the SMAP
  Ethernet controller, enough for the game's own Sony IOP modules (DEV9, SMAP, INET...) to find a network. The network
  capsule (`scripts/prepare_net_runtime.py`, `GT4_NET_RUNTIME_SOURCE`) routes the DEV9/SPEED window and DEV9 DMA there,
  answers DDIOC_MODEL 1 (expansion bay) only while the LAN is on, and reports loaded modules to `native/iop_modules.cpp`
  (SMAP checks the DEV9 module's version). A built-in DHCP server and ARP answer give each console 192.168.0.N.
- **Transport**: each Ethernet frame is one UDP datagram on port `GT4_NET_PORT` (31800). A small virtual switch learns
  which peer each MAC address came from; broadcasts and unknown destinations go to every peer and to the local network's
  broadcast address. Unnamed senders are accepted only from private ranges (10/8, 172.16/12, 192.168/16, 169.254/16,
  loopback) and 100.64.0.0/10 (Tailscale and similar), so an open port lets nobody else in.
- **LAN menus** (`launcher/crates/gt4l-disc/src/spec2_lan.rs`, on the disc overlays of docs/fork/DISC-OVERLAY.md): at Play the launcher reads two
  Adhoc script files from the player's `GT4.VOL`, changes them and compresses them again into their own slots, and writes
  `lan-menus.overlay` next to the prepared files. The game lays those byte ranges over the image as it reads it; the
  overlay is refused as a whole if the image size or any original range differs. The image is never written.
  - `projects/arcade/arcade.adc`: `LANBattle.visible = 0` and `LANBattleBG.visible = 0` become 1.
  - `projects/network/network.adc`: the project start tests `major_menu_page == ""` before
    `startPage(NetworkProject[major_menu_page])`, but Arcade sets `major_menu_page = "MatchingRoot"` first, so the page is
    nil and the game jumps to address 0. The test becomes `!= "EntryRoot"` (the only network page a caller puts there):
    same instruction count, and Adhoc jumps are instruction indices.

### Two bugs of the beta

**Confirmed** (two instances on one PC, traces of the IOP thread, the EE NetObject manager and the race loader):

1. **RTINETB receive** (IOP). The reader thread (0x1A88, priority 63) can call `sceInetRecvFrom` before the sender thread
   has opened the socket; the -508 it gets goes to the EE as an error record and the EE stops reading, so two consoles
   never pair. The runtime patches the IOP module once loaded (found by its message string, every instruction checked):
   a failed `sceInetRecvFrom` waits about 200 ms and reports nothing. 2 ms was not enough: a retry while the socket was
   still being opened blocked for good. `GT4_NET_RECV_PATCH=0` turns it off.
2. **Race load wait** (EE). The LAN race loader (0x107EB8) sets member state 2 and waits for every member through
   0x474D98, which passes the session timeout at 0x676A5C straight to a millisecond wait (0x474BA8). Every other reader
   multiplies that value by 1000 (it holds 32: seconds), so the console that finished loading first gave up after 32 ms
   and went back to Course Select while the other started the race alone. The EE code is translated ahead of time, so the
   fix changes data, not code: while a member is between "Pre-Grid done" and the end of that wait the value reads 32000,
   and it is put back right after. `GT4_NET_SYNC_FIX=0` turns it off.

## Building

Both games need a network capsule and an EE library with more entries than the pinned one: the LAN code paths call
functions the pinned seed sets never reached, and the game halts there ("no translated code").

| Piece | Spec II 1.10 | GT4 v2.00 |
|---|---|---|
| network capsule | `prepare_net_runtime.py <assets> private/fork-net5-runtime private/slice276-spec2-iop-runtime` (`sif.cpp` from that capsule) | `prepare_net_runtime.py <assets> private/fork-v200-net-runtime` (`sif.cpp` from the donor's) |
| translated ELF | the pinned one (`private/slice405-spec2-aspect-producer/SCUS_974.36.aspect.elf`) | the pinned one of the release build (the aspect patch table and the slice208 seeds: 138,813 entries) |
| extra seeds | `tools/fork/missing_entries.py <hooked units> <ELF> missing.txt` plus the pinned seeds (Spec II: 1,329 + 923) | the same, run until it finds none (v2.00: 1,104 pinned + 1,257 found, 142,261 entries) |
| units | translate with the merged seeds, then `scripts/camera360_units.py spec2 ...` (the extra entries leave its hooked units unchanged) | translate with the merged seeds, then `tools/fork/camera360_units_any.py v200 ...` |
| EE library | `tools/ee_producer` (`GT4_BUILD_TRANSLATOR=OFF`, `GT4_FAST_HEADERS=ON`, `/clang:-msse4.1`) | the same |
| game | the release configuration plus `-DGT4_NET_RUNTIME_SOURCE=<network capsule>` and `-DGT4_EE_LIBRARY=<library> -DGT4_EE_LIBRARY_SHA256=<its hash>` | the same |

`camera360_units_any.py` is `scripts/camera360_units.py` with every check kept but the whole-text hash of the hooked units:
extra entries add case labels, so the hooked units' text and a call's entry index into its callee's unit change. On the
pinned translation it gives exactly the pinned units (output inventory `833876822d81729d`, v2.00).

The v2.00 inputs other than the EE library are the release ones, rebuilt from the disc and matching their pins: VU0
image and table (`private/slice160-vu0-image`, `private/slice394-v200-vu0-gen`), performance capsule
`private/slice262-frame-cost-runtime` (`--mtvu --gs-stream --frame-cost --vu0-aot`). The license guard is today's
(`private/slice277-license-guard-runtime`, the Spec II one): the slice262 guard pin is an older overlay.

## Variables

| Variable | Meaning |
|---|---|
| `GT4_NET=1` | the adaptor (the launcher's switch sets it) |
| `GT4_NET_PEERS` | more peers, `host[:port]` separated by commas (the launcher adds the tailnet's PCs) |
| `GT4_NET_PEER` | one peer, as before (also turns the adaptor on) |
| `GT4_NET_PORT` | the local UDP port, 31800 by default |
| `GT4_NET_DISCOVERY=0` | no frames to the local broadcast address (named peers only) |
| `GT4_NET_MAC` | a MAC override; by default 00:04:1F plus a hash of the computer name |
| `GT4_DISC_OVERLAY` | the overlay file (the launcher sets it) |
| `GT4_NET_TRACE=1/2`, `GT4_NET_SYNC_WATCH=1` | traces: frames and registers; the race start barrier |

Two instances on one PC: give each its own port, MAC and the other as its peer, for example
`GT4_NET_PORT=31800 GT4_NET_MAC=00:04:1F:00:00:01 GT4_NET_PEER=127.0.0.1:31801` and the mirror for the second.

## Checks and limits

- Tested: two instances on one PC, on the original Spec II 1.10 image with the overlay, pair in Multi-LAN Race and race
  at Fuji with both cars visible (2026-12-07); the switch off boots to the title with no UDP port open; the launcher's
  Play writes the overlay and starts the adaptor.
- Automated: `cargo test` (`gt4l-core` lan, `gt4l-disc` spec2_lan, plus an ignored test on the real image).
- Not tested yet: two PCs, and PCs in different homes over Tailscale (latency over the internet is untested).
- Each console's address 192.168.0.N comes from its MAC; two PCs whose names hash to the same N (about 1 in 250) need
  `GT4_NET_MAC` on one of them.
- GT4 v2.00 (2026-12-07): two instances on one PC pair in Multi-LAN Race and race at Fuji with both cars visible and
  both race clocks running. The menu is native (no overlay). The IOP receive fix applies (found at 0x000EE508). The EE
  stack differs from Spec II (no NetObject manager), so the race load wait fix logs "not applied (code differs)", and no
  load wait bug showed.
- The first v2.00 runs halted twice on functions the seed search missed: a frame set up by the second instruction, then
  a function after a tail call (`j`). `missing_entries.py` now covers both.
- The launcher's switch serves both games; GT4 gets no overlay. Its game executable must be a network build
  (configured with `GT4_NET_RUNTIME_SOURCE`).
- The ready-made configuration was checked in GT4 v2.00: listed as GT4Recomp LAN, Connect gets an address.
- **Known issue (Spec II only):** after Multi-LAN Connect, leaving with Square and starting an Arcade single race, the
  race never loads. The EE main thread waits in a libkernel sleep (a semaphore at 0x005DB180) whose software timer alarm
  never fires. It is not caused by either fix above (both off: same hang), does not happen with the adaptor on but the
  LAN menu never entered, and GT4 v2.00 loads fine after the same steps. Workaround: restart the game after using the
  LAN menu. Root cause still open.
