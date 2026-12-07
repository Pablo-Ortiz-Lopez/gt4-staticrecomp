# Fork: Spec II course movies

Spec II's Course Select shows a still picture where GT4 plays a short movie of each course: the game asks for
`mpeg/main/<course code>.pss` as GT4 does, but the Spec II disc carries only five of those movies. GT4 NTSC keeps one
movie per course in the `GT4.VOL` of its second layer.

With **Settings > General > Course movies in Spec II** on (off by default), Play writes a disc overlay (version 2, see
[DISC-OVERLAY.md](DISC-OVERLAY.md)) from the player's two images and passes it in `GT4_DISC_OVERLAY_MOVIES`:

- the GT4 movies are added after the end of the Spec II image, read straight from the GT4 image (nothing is copied);
- Spec II's `GT4.VOL` catalogue is rewritten so `mpeg/main` lists them: the leaf holding that folder is split into the
  leaves the new records need and its parent index page points to them (split too when full, the root then gets the
  new separator);
- every new record is then looked up through the index as the game does, and every movie must start with an MPEG pack
  header, before the overlay is written.

Courses GT4 has no movie for take the movie of the same place (for example the gymkhana layouts, the 24-hour Sarthe,
the Test Course lengths, `r_` reversed layouts). With the two Spec II 1.10 images and GT4 NTSC: 102 of the 112 courses
get a movie, from 59 GT4 movies (about 1.6 GB read from the GT4 image, never copied).

The overlay is made again when either image changes (`course-movies.key` next to it in the prepared folder). Without a
usable GT4 image (not set up, not readable, not GT4) Play goes on without the movies and the log says why.

Code: `launcher/crates/gt4l-disc/src/spec2_movies.rs` (catalogue format in its header comment). Checks: unit tests of
the page reader and writer, the index lookup and the catalogue rebuild; `tests/spec2_movies_real.rs` (ignored) makes the
overlay from real images given in `GT4_SPEC2_ISO` and `GT4_NTSC_ISO`.
