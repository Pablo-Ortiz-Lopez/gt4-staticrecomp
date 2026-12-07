# Fork: Spec II course movies and asset discs

Spec II's Course Select shows a still picture where GT4 plays a short movie of each course: the game asks for
`mpeg/main/<course code>.pss` as GT4 does, but the Spec II disc carries only five of those movies. Gran Turismo 4 keeps
one movie per course in the `GT4.VOL` of its second layer; Tourist Trophy keeps the courses it shares with GT4 as
`tt_<course>.pss`. Spec II is NTSC, so only NTSC movies play; a PAL disc's are converted first (see below).

## Asset discs

**Settings > Games > Asset discs** links disc images the launcher only reads assets from. They are not playable and
never set up as a game: the section says so, each row carries an "Assets only" tag, and the launcher reads them where
they are, without copying or changing them. Add accepts Gran Turismo 4 of any region and Tourist Trophy (identified by
the volume, the `SYSTEM.CNF` serial and the course movies its catalogue lists) and refuses any other disc with the
reason. The list keeps only the paths, in `asset-discs.json` next to `settings.toml`
(`launcher/crates/gt4l-disc/src/asset_discs.rs`).

## Course movies

With **Settings > General > Course movies in Spec II** on (off by default), Play writes a disc overlay (version 2, see
[DISC-OVERLAY.md](DISC-OVERLAY.md)) and passes it in `GT4_DISC_OVERLAY_MOVIES`. The sources are, in order, the Gran
Turismo 4 image set up in the launcher, then the asset discs in the order they were added; each gives the courses the
ones before it have no movie for.

- the movies are added after the end of the Spec II image, read straight from the source images (nothing is copied);
- Spec II's `GT4.VOL` catalogue is rewritten so `mpeg/main` lists them: the leaf holding that folder is split into the
  leaves the new records need and its parent index page points to them (split too when full, the root then gets the
  new separator);
- every new record is then looked up through the index as the game does, and every movie must start with an MPEG pack
  header, before the overlay is written.

Courses no source has a movie for take the movie of the same place (for example the gymkhana layouts, the 24-hour
Sarthe, the Test Course lengths, `r_` reversed layouts).

Only movies in Spec II's own picture size (640x448, NTSC at 29.97 fps) are used. A PAL disc's course movies are
640x512 at 25 fps, and Spec II's movie player stops the game on them (**Confirmed**: with GT4 PAL as the source the game
halted on entering World Circuits, "missing code at 0x803F3F3E"); they are counted apart, shown on the Games tab as not
usable until converted, and left out.

## Converting a PAL disc's movies

**Convert for Spec II**, on an asset disc with PAL movies, re-encodes them to Spec II's format with ffmpeg and keeps
them in `<data>\games\spec2\converted-movies\<image name>\<course>.pss`; Play then reads that folder right after its
disc (`launcher/crates/gt4l-disc/src/pal_movies.rs`, `pss.rs`).

- ffmpeg is a separate free program (GPL) the launcher runs as its own process and never includes, as the PCSX2 GS
  (decision 0070). It is, in order: the one chosen with **Choose ffmpeg…** (kept in `ffmpeg-path.txt` next to
  `settings.toml`); the one **Download ffmpeg** fetched when the player asked (one pinned build, gyan.dev's essentials
  9.1 from `GyanD/codexffmpeg` on GitHub, 119,467,219 bytes, SHA-256 checked before use; only `ffmpeg.exe` is kept, in
  `<data>\tools\ffmpeg`); an `ffmpeg.exe` on `PATH`. Without one the button is off and the section says why.
- Each movie's video is taken out of its `.pss`, re-encoded to 640x448 at 29.97 fps (lanczos scaling) at a constant
  9 Mbit/s with closed groups of 18 pictures and two B pictures (with a variable rate the PS2's picture decoder shows
  black or stalls: **Confirmed** with the PAL intro), the repeated sequence headers ffmpeg writes are dropped and the
  display extension says NTSC, and it is laid out as the disc's movies are (16 KiB packs of four 4 KiB packets, the
  first picture's time kept). The course movies have no sound.
- A movie is written under a temporary name and renamed when whole; one already converted is kept. Measured: Tourist
  Trophy's 37 movies in 23 s (875 MB), GT4 PAL's 57 in about 35 s.
- **Confirmed** in game (Spec II 1.10, input replay): with only Tourist Trophy's converted movies as the source, World
  Circuits plays the Fuji Speedway 90's movie without a stop.

With the Spec II 1.10 images (112 courses), measured:

| Sources | Courses with a movie | Movies read | Left out (PAL) |
|---|---|---|---|
| GT4 NTSC | 102 | 59 (about 1.6 GB, never copied) | 0 |
| GT4 PAL | 6 | 1 | 57 |
| GT4 PAL, then its converted movies | 96 | 53 | 57 |
| GT4 PAL, then GT4 NTSC | 102 | 59 | 57 |
| Tourist Trophy (PAL) | 0 | 0 | 36 |
| Tourist Trophy, converted | 58 | 36 | 0 |

Confirmed in game (Spec II 1.10, GT4 NTSC as source): World Circuits plays the movies of Tsukuba Wet and Fuji Speedway
90's in the course preview.

The overlay is made again when any image changes (`course-movies.key` next to it in the prepared folder). Without a
usable source Play goes on without the movies and the log says why.

## The PAL opening

**PAL opening and music** (Settings > General, off by default; one option for this section, the next and Gran Turismo 4,
below) makes Spec II open with the European Gran Turismo 4
opening (another song) instead of its own `opening_us.pss`. It comes through the same overlay: the `opening_us.pss`
record of `mpeg/main` points at the `opening` movie of the first source that has one Spec II can play, in practice a
PAL GT4 disc's converted folder (`Wants::intro` in `spec2_movies.rs`). Without such a source Spec II plays its own.

- The conversion keeps a movie's sound: the opening's two ADPCM substreams of private stream 1 (`ff a1 00 01` and
  `ff a1 00 02`) are copied byte for byte (`pss::audio_of`) and interleaved as on the disc: the movie starts with video,
  and a pair goes out once the pictures packed in full cover the time where it starts (`pss::mux`). The PAL disc's
  third substream (`ff 90 00 00`) is left out, as Spec II's own opening has none.
- **Confirmed** in game (Spec II 1.10, the launcher's own conversion, frames dumped): the PAL opening plays to its
  credits. Its sound is the PAL disc's, byte for byte, in the layout heard in game before (the whole opening with its
  song, 3 min 20 s, from a file made by hand the same way and of the same size).

## The PAL music

The same option (**PAL opening and music**) gives Spec II the songs only the European Gran Turismo 4
has, read from a PAL GT4 asset disc, through the same overlay (`Wants::music`; the music list in `mads.rs`):

- Spec II's music is in `sound_gt/ads/us`: 65 race and photo tracks, listed in `ads.inf` (`MADS`: a table of id, file,
  title, artist and genre). The PAL disc's is in `bgm/uk` of the `GT4.VOL` on its first layer (its movies are in another
  volume on the second): 97 tracks, of which 32 Spec II lacks (`race_07`..`race_18`, `race_21`..`race_34`,
  `race_85`..`race_90`).
- Spec II keeps its 65 ids and file names; slot n points at the n-th of those 32 tracks (again from the first when they
  run out), read byte for byte from the PAL image, and the music list gets their title, artist and genre. The list is
  Spec II's own with the new texts added at its end, written next to the overlay (`spec2-music.inf`: an overlay record
  cannot lie past the disc's end) and read like a source. The `.adm` files are not touched.
- **High confidence:** the result is the same as a community-made Spec II image with the European music that the
  contributor plays (compared: the same track table, entry by entry; the same 32 PAL files in the same slots). Not yet
  heard in game through the overlay.

## Media packs

A media pack is what the asset discs give, in one zip, so another player needs only their own game disc (no PAL disc,
no Tourist Trophy, no ffmpeg). Settings > Games: **Export media pack** writes it, **Import media pack** unpacks one into
`<data>\media\<name>`, and the overlays of both games read every imported pack after the asset discs, like any other
source.

- `media.json`: `kind` `gt4recomp-media`, `format` 1, the courses with a movie, the music files with the modification
  time their disc record carries, and the names of the sources.
- `movies/<course>.pss`: movies Spec II can play, the PAL opening as `opening.pss`. A course the exporter's Gran
  Turismo 4 image has a movie for is left out, since the other player has that disc too.
- `music/<file>`: the PAL music list (`bgm/uk/ads.inf`) and the tracks the game's own list (`bgm/us`) lacks, byte for
  byte.

**Confirmed** (2026-12-07, `tests/media_pack_real.rs`): a pack from the PAL disc, Tourist Trophy and their converted
movies (3 movies, 33 music files, 1.15 GB) gives Spec II v1.10 and GT4 v2.00 the same overlay summary and the same music
list as the discs themselves (Spec II: 102 course movies, the PAL opening, 32 PAL tracks).

Code: `launcher/crates/gt4l-disc/src/media_pack.rs`. The pack holds content of the player's own discs; it is made on
their PC and never shipped.

## Gran Turismo 4 (v2.00)

The same option gives Gran Turismo 4 (NTSC) the PAL opening and music too (`gt4_overlay_bytes` in `spec2_movies.rs`,
`ensure_gt4_overlay`; Play passes it in `GT4_DISC_OVERLAY_PAL`). The sources are the asset discs only (the game's own
image is the one changed):

- GT4 NTSC's music is in `bgm/us` of the `GT4.VOL` on its first layer, with the same 65-track list as Spec II; its
  slots get the PAL tracks the same way, and the music list is written next to the overlay.
- Its opening is `mpeg/main/opening_us.pss` in the volume on its second layer, so that catalogue changes too: the
  overlay has one record per catalogue (both rewritten in place, each changed record looked up through the index).
- NTSC Gran Turismo 4 plays 640x448 too, so the opening is the converted one, as for Spec II.
- **Confirmed** in game for the opening (v2.00 built from this branch, frames every 15 vblanks): the overlay lays 2
  ranges and 34 extents, and the movie played is the PAL one. Both openings show the same pictures; they differ in
  timing. The game's closing logo is bright from 193.0 s to 197.0 s of the movie, which matches the converted PAL movie
  (193.0 to 197.25 s). The NTSC movie's logo runs from 192.0 to 194.75 s.
- **High confidence** for the music: made from the real images (32 tracks; an ignored test in
  `tests/spec2_movies_real.rs`, `GT4_NTSC_ISO`), the same way as Spec II's; not heard in game.

Code: `launcher/crates/gt4l-disc/src/spec2_movies.rs` (catalogue format in its header comment). Checks: unit tests of
the page reader and writer, the index lookup, the catalogue rebuild, the asset disc list, the movie layout (a
converted movie reads back to the same picture stream in 16 KiB packs) and the ffmpeg settings; `tests/spec2_movies_real.rs`
(ignored) makes the overlay from real images given in `GT4_SPEC2_ISO` and `GT4_MOVIE_SOURCES`.
