# Fork: two-player split screen

GT4's own two-player mode (Arcade "2P Battle") needs a controller in the second PS2 port. The donor runtime already models
two ports (`g_pads[2]` in `runtime/src/iop/sio2.cpp`) but only port 1 is ever connected and fed. This fork:

- adds `set_connected()` to the memory card capsule (`scripts/prepare_memcard_flush.py --second-pad`; without the flag the
  capsule is the slice200 one, sha256 `8e3bf667...`);
- reads a second controller in the game window (`native/window.cpp` `poll_second_player`, `ControllerInput` with `player`
  2): a controller that is not player 1's nor the wheel's. Port 2 is plugged in while that controller is open. Player 1
  always comes first: while player 1 has no controller, player 2 hands its own back. The keyboard stays player 1's.
  `GT4_SECOND_PAD=0` at run time leaves port 2 empty;
- CMake defines `GT4_SECOND_PAD` for `gt4vulkan` when the memcard capsule receipt has `second_pad`.
- lets the player choose both controllers on the launcher's Controls page (owner, 2026-12-07). The controller row only
  chooses the pad shown (its name says which player it is); two radio buttons below it, Player 1 and Player 2, make that
  pad one player or the other, and none is checked for a pad that plays for nobody. Making a pad one player moves the
  other player's pad: player 2's pad made player 1 swaps them. The choices are the `controller` and `controller_2`
  settings, written to game.ini as `pad` and `pad2` (`GT4_PAD`, `GT4_PAD2`). Player 2 reads its choice among the pads
  that are not player 1's, else the first of them; player 1, when its own pad is missing, takes controller 1 of the pads
  player 2 has not chosen (`native/pad_choice.cpp`, the same rule as `gt4l-platform` `pad::players`).

## Building it

The game executable needs the memory card capsule made with `--second-pad`:
`scripts/prepare_memcard_flush.py --second-pad --output <capsule>`, then configure with
`-DGT4_MEMCARD_RUNTIME_SOURCE=<capsule>`; CMake sees `second_pad` in the receipt and defines `GT4_SECOND_PAD`.
Without the flag the capsule is the pinned slice200 one and the game is built exactly as before.

## Test (2026-12-06)

`gt4vulkan-spec2.exe` (96,160,768 bytes, plain Release) in place of `game/gt4-spec2.exe` of a portable 1.3.0 copy, two
virtual Xbox 360 pads (ViGEmBus + vgamepad), PCSX2 GS renderer: the log shows `controller port 2 plugged in (player 2)`;
Arcade > 2-player split screen accepts both players' car choices (each from its own pad) and the race runs at 60 FPS
(28,900 frames, GS mean 16.67 ms). Each pad drives only its own car: Cross held on one pad takes that car to 91-96 km/h
while the other stays still. The game closes normally. With two identical pads, the one the launcher selects is player 1
(here the second virtual pad created).
