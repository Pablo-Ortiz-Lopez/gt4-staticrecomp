# Fork: disc overlays

A disc overlay changes a few bytes of the player's disc, or adds data of another of the player's discs after its end,
as the game reads the image. No image is ever written or copied. The launcher writes each overlay from the player's own
discs; nothing of a disc is in the repository.

- **Format** (`native/disc_overlay.hpp`): version 1 holds byte ranges laid over the image, each with the FNV-1a 64 of
  the bytes it replaces. Version 2 adds source files (other disc images, each checked by size and the hash of one range)
  and extents after the image's end that read from them; the disc as read then ends after the last extent.
- **Several at once:** every variable whose name starts with `GT4_DISC_OVERLAY` names one overlay (one per feature);
  they are joined and must not overlap.
- **When:** `open_window` lays them before the runtime boots, and the runtime keeps the disc opened through them.
- **Safety:** an overlay for another image size, a record whose original bytes differ, a source of another size or
  content, or overlapping overlays leave the disc exactly as it is, with the reason in the log (`[disc-overlay]`).

Checks: CTest `native_disc_overlay` (both versions, refusals, reads across the image's end, gaps, joining).
