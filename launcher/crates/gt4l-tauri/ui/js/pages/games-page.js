/*
 * Settings > Games (TASK-101): the two games, installed or not, the disc image each reads, its size and where it is.
 * Commands (js/games.js): games_list, setup_choose_disc + setup_start (Install, Update), games_remove.
 * Fork: below the games, the asset discs (asset_discs_list, asset_discs_add, asset_discs_remove): not playable.
 *   - Install: opens the disc picker for that game and runs its setup (the Setup page shows the progress).
 *   - Update: the same with a new disc image; it is checked and replaces the old link only when it passes.
 *   - Remove: deletes the prepared files of that game (and the launcher's own copy of the image, in an older install), after
 *     asking. An image the player keeps elsewhere is never touched, and its saves and replays are kept.
 */
(function (root) {
  "use strict";
  var GT4 = (root.GT4 = root.GT4 || {});
  var h = GT4.ui.h;

  GT4.tabPages = GT4.tabPages || {};
  GT4.tabPages.games = function (content, host) {
    var list = h("div", { class: "games-list" });
    var firstButton = null;

    function started() {
      GT4.go("#/setup");
    }

    function confirmRemove(game) {
      var size = GT4.games.size(game.size_bytes);
      GT4.ui.openDialog({
        title: GT4.t("games.remove_title", { game: game.name }),
        text: GT4.t(game.linked ? "games.remove_text_linked" : "games.remove_text", { size: size ? " (" + size + ")" : "" }),
        buttons: [
          { label: GT4.t("common.cancel") },
          {
            label: GT4.t("common.remove"),
            primary: true,
            danger: true,
            run: function () {
              GT4.games.remove(game.id).then(function (view) {
                GT4.ui.toast(GT4.t("games.removed", { game: game.name }));
                paint(view);
              }, function (err) {
                GT4.ui.toast(GT4.errorText(err), true);
              });
            }
          }
        ]
      });
    }

    function card(game) {
      // The detail: the status, what tells this image apart (region and version, or the Spec II image) and its size.
      var status = game.installed
        ? [GT4.t("games.installed"), game.variant || "", game.image_bytes ? GT4.games.size(game.image_bytes) : ""]
          .filter(Boolean).join(" · ")
        : (game.damaged ? GT4.t("games.missing_reason", { reason: game.reason }) : GT4.t("games.not_installed"));
      var buttons = [];
      if (game.installed) {
        buttons.push(h("button", {
          class: "btn small", type: "button",
          on: { click: function () { GT4.games.installGame(game.id, started); } }
        }, GT4.t("games.update")));
        buttons.push(h("button", {
          class: "btn small danger", type: "button",
          on: { click: function () { confirmRemove(game); } }
        }, GT4.t("common.remove")));
      } else {
        buttons.push(h("button", {
          class: "btn small primary", type: "button",
          on: { click: function () { GT4.games.installGame(game.id, started); } }
        }, game.damaged ? GT4.t("games.choose_disc") : GT4.t("common.install")));
        if (game.damaged) {
          buttons.push(h("button", {
            class: "btn small danger", type: "button",
            on: { click: function () { confirmRemove(game); } }
          }, GT4.t("common.remove")));
        }
      }
      return h("div", { class: "row game-row", data: { gameId: game.id } }, [
        h("div", { class: "k" }, [
          h("span", { text: game.title || game.name }),
          h("span", { class: "val", text: status }),
          game.image_path
            ? h("span", { class: "game-image", title: game.image_path, text: GT4.t("games.image_at", { path: game.image_path }) })
            : null
        ]),
        h("div", { class: "ctl" }, buttons)
      ]);
    }

    // The entrance runs once, on the first draw (TASK-114 rc5). Every draw keeps the view in memory (GT4.cache.games).
    var entering = true;
    function paint(view) {
      GT4.ui.clear(list);
      view.games.forEach(function (game) {
        list.appendChild(card(game));
      });
      firstButton = list.querySelector("button");
      GT4.cache.games = view;
      if (entering) {
        entering = false;
        GT4.enterAnimation(content);
      }
    }

    content.appendChild(h("h1", { text: GT4.t("games.page_title") }));
    content.appendChild(h("p", {
      class: "note",
      text: GT4.t("games.page_note")
    }));
    content.appendChild(list);

    // Fork: asset discs. Images the launcher only reads assets from (the course movies of Spec II); not playable, never
    // set up as a game. Commands: asset_discs_list, asset_discs_add (the picker), asset_discs_remove,
    // asset_discs_convert (a PAL disc's movies, with ffmpeg; progress in asset-convert-progress) and
    // asset_discs_choose_ffmpeg, asset_discs_download_ffmpeg (the pinned build, only when the player asks).
    var assets = h("div", { class: "games-list asset-discs" });
    var ffmpegFound = null;
    var converting = {};
    GT4.games.assetProgress = function (payload) {
      var button = converting[payload.path];
      if (button) {
        button.textContent = GT4.t("games.asset_converting", { done: payload.done, total: payload.total });
      }
    };
    if (!GT4.games.assetProgressListening) {
      GT4.games.assetProgressListening = true;
      GT4.backend.listen("asset-convert-progress", function (payload) {
        if (GT4.games.assetProgress) {
          GT4.games.assetProgress(payload);
        }
      });
    }
    function convertButton(disc) {
      var button = h("button", {
        class: "btn small", type: "button",
        on: {
          click: function () {
            if (converting[disc.path]) {
              return;
            }
            converting[disc.path] = button;
            button.disabled = true;
            button.textContent = GT4.t("games.asset_converting", {
              done: 0,
              total: typeof disc.unconverted_movies === "number" ? disc.unconverted_movies : disc.other_format_movies
            });
            GT4.backend.call("asset_discs_convert", { path: disc.path }).then(function (view) {
              delete converting[disc.path];
              GT4.ui.toast(GT4.t("games.asset_convert_done"));
              paintAssets(view);
            }, function (err) {
              delete converting[disc.path];
              GT4.ui.toast(GT4.errorText(err), true);
              GT4.backend.call("asset_discs_list", {}).then(paintAssets);
            });
          }
        }
      }, GT4.t("games.asset_convert"));
      button.disabled = !ffmpegFound;
      return button;
    }
    // Whether a disc has movies to convert: the ones the games will use from it that are not converted yet (the launcher
    // counts them given the discs ahead of it), or, when it could not, any PAL movie not converted.
    function needsConverting(disc) {
      if (!disc.ok) {
        return false;
      }
      if (typeof disc.unconverted_movies === "number") {
        return disc.unconverted_movies > 0;
      }
      return disc.other_format_movies > (disc.converted_movies || 0);
    }
    function convertText(disc) {
      var count = typeof disc.unconverted_movies === "number"
        ? disc.unconverted_movies
        : Math.max(0, disc.other_format_movies - (disc.converted_movies || 0));
      if (!count) {
        return "";
      }
      return count === 1 ? GT4.t("games.asset_to_convert_one") : GT4.t("games.asset_to_convert", { count: count });
    }
    function assetRow(disc) {
      var name = disc.ok ? disc.name + (disc.region ? " (" + disc.region + ")" : "") : disc.path.split(/[\\/]/).pop();
      var detail = disc.ok
        ? [disc.serial, convertText(disc), GT4.games.size(disc.size_bytes)].filter(Boolean).join(" · ")
        : GT4.t("games.asset_missing", { reason: disc.reason });
      return h("div", { class: "row asset-row" }, [
        h("div", { class: "k" }, [
          h("span", { text: name }),
          h("span", { class: "game-tag", text: GT4.t("games.assets_tag") }),
          h("span", { class: "val", text: detail }),
          h("span", { class: "game-image", title: disc.path, text: GT4.t("games.image_at", { path: disc.path }) })
        ]),
        h("div", { class: "ctl" }, [
          needsConverting(disc) ? convertButton(disc) : null,
          h("button", {
            class: "btn small danger", type: "button",
            on: {
              click: function () {
                GT4.backend.call("asset_discs_remove", { path: disc.path }).then(function (view) {
                  GT4.ui.toast(GT4.t("games.asset_removed"));
                  paintAssets(view);
                }, function (err) {
                  GT4.ui.toast(GT4.errorText(err), true);
                });
              }
            }
          }, GT4.t("common.remove"))
        ])
      ]);
    }
    // Fork: media packs (media_pack_export with media-export-progress, media_pack_import, media_pack_remove).
    function packRow(pack) {
      var detail = [GT4.t("games.pack_detail", { movies: pack.movies, music: pack.music }),
        pack.has_opening ? GT4.t("games.pack_opening") : "", GT4.games.size(pack.size_bytes)].filter(Boolean).join(" · ");
      return h("div", { class: "row asset-row" }, [
        h("div", { class: "k" }, [
          h("span", { text: pack.name }),
          h("span", { class: "game-tag", text: GT4.t("games.pack_tag") }),
          h("span", { class: "val", text: detail }),
          h("span", { class: "game-image", title: pack.path, text: GT4.t("games.pack_at", { path: pack.path }) })
        ]),
        h("div", { class: "ctl" }, [
          h("button", {
            class: "btn small danger", type: "button",
            on: {
              click: function () {
                GT4.backend.call("media_pack_remove", { path: pack.path }).then(function (view) {
                  GT4.ui.toast(GT4.t("games.pack_removed"));
                  paintAssets(view);
                }, function (err) {
                  GT4.ui.toast(GT4.errorText(err), true);
                });
              }
            }
          }, GT4.t("common.remove"))
        ])
      ]);
    }
    var exportButtonNow = null;
    if (!GT4.games.mediaProgressListening) {
      GT4.games.mediaProgressListening = true;
      GT4.backend.listen("media-export-progress", function (payload) {
        if (GT4.games.mediaProgress) {
          GT4.games.mediaProgress(payload);
        }
      });
    }
    GT4.games.mediaProgress = function (payload) {
      if (exportButtonNow && payload.total) {
        exportButtonNow.textContent = GT4.t("games.pack_exporting", { percent: Math.floor(payload.done * 100 / payload.total) });
      }
    };
    function exportButton() {
      var button = h("button", {
        class: "btn small", type: "button",
        on: {
          click: function () {
            if (exportButtonNow) {
              return;
            }
            exportButtonNow = button;
            button.disabled = true;
            GT4.backend.call("media_pack_export", {}).then(function (done) {
              exportButtonNow = null;
              button.disabled = false;
              button.textContent = GT4.t("games.pack_export");
              if (done) {
                GT4.ui.toast(GT4.t("games.pack_exported", { movies: done.movies, music: done.music }));
              }
            }, function (err) {
              exportButtonNow = null;
              button.disabled = false;
              button.textContent = GT4.t("games.pack_export");
              GT4.ui.toast(GT4.errorText(err), true);
            });
          }
        }
      }, GT4.t("games.pack_export"));
      return button;
    }
    function importButton() {
      return h("button", {
        class: "btn small", type: "button",
        on: {
          click: function () {
            GT4.backend.call("media_pack_import", {}).then(function (view) {
              if (view) {
                GT4.ui.toast(GT4.t("games.pack_imported"));
                paintAssets(view);
              }
            }, function (err) {
              GT4.ui.toast(GT4.errorText(err), true);
            });
          }
        }
      }, GT4.t("games.pack_import"));
    }
    function downloadButton(view) {
      var button = h("button", {
        class: "btn small", type: "button",
        on: {
          click: function () {
            button.disabled = true;
            button.textContent = GT4.t("games.ffmpeg_downloading");
            GT4.backend.call("asset_discs_download_ffmpeg", {}).then(function (next) {
              GT4.ui.toast(GT4.t("games.ffmpeg_downloaded"));
              paintAssets(next);
            }, function (err) {
              GT4.ui.toast(GT4.errorText(err), true);
              button.disabled = false;
              button.textContent = GT4.t("games.ffmpeg_download", { size: GT4.games.size(view.ffmpeg_download_bytes) });
            });
          }
        }
      }, GT4.t("games.ffmpeg_download", { size: GT4.games.size(view.ffmpeg_download_bytes) }));
      return button;
    }
    function paintAssets(view) {
      ffmpegFound = view.ffmpeg || null;
      GT4.ui.clear(assets);
      view.discs.forEach(function (disc) {
        assets.appendChild(assetRow(disc));
      });
      (view.packs || []).forEach(function (pack) {
        assets.appendChild(packRow(pack));
      });
      if (!view.discs.length && !(view.packs || []).length) {
        assets.appendChild(h("p", { class: "note", text: GT4.t("games.assets_none") }));
      }
      assets.appendChild(h("div", { class: "advanced-foot" }, [
        h("button", {
          class: "btn small", type: "button",
          on: {
            click: function () {
              GT4.backend.call("asset_discs_add", {}).then(function (added) {
                if (added) {
                  paintAssets(added);
                }
              }, function (err) {
                GT4.ui.toast(GT4.errorText(err), true);
              });
            }
          }
        }, GT4.t("games.assets_add")),
        h("button", {
          class: "btn small", type: "button",
          on: {
            click: function () {
              GT4.backend.call("asset_discs_choose_ffmpeg", {}).then(function (chosen) {
                if (chosen) {
                  paintAssets(chosen);
                }
              }, function (err) {
                GT4.ui.toast(GT4.errorText(err), true);
              });
            }
          }
        }, GT4.t("games.ffmpeg_choose")),
        ffmpegFound ? null : downloadButton(view),
        view.discs.some(function (disc) { return disc.ok; }) ? exportButton() : null,
        importButton()
      ]));
      assets.appendChild(h("p", { class: "note", text: GT4.t("games.pack_note") }));
      var palLeft = view.discs.some(function (disc) {
        return needsConverting(disc);
      });
      if (palLeft || ffmpegFound) {
        assets.appendChild(h("p", {
          class: "note",
          text: ffmpegFound ? GT4.t("games.ffmpeg_at", { path: ffmpegFound }) : GT4.t("games.ffmpeg_none")
        }));
      }
    }
    content.appendChild(h("section", { class: "settings-section" }, [
      h("h2", { class: "section-head", text: GT4.t("games.assets_title") }),
      h("p", { class: "note", text: GT4.t("games.assets_note") }),
      // What the launcher takes from them, as a list (owner, 2026-12-07).
      h("ul", { class: "note-list" }, ["games.assets_gives_movies", "games.assets_gives_opening", "games.assets_gives_music"].map(function (key) {
        return h("li", { text: GT4.t(key) });
      })),
      h("p", { class: "note", text: GT4.t("games.assets_note_discs") }),
      assets
    ]));
    GT4.backend.call("asset_discs_list", {}).then(paintAssets, function (err) {
      GT4.ui.toast(GT4.errorText(err), true);
    });

    host.hints([]);
    host.entry(function () { return firstButton || content.querySelector("button"); });

    // TASK-114 rc5: the list read before draws at once and is read again behind; it is drawn again only when it changed.
    // Until a list is known, the loading line shows (after 300 ms) instead of an empty page.
    if (GT4.cache.games) {
      paint(GT4.cache.games);
    }
    var cancelLoading = GT4.loadingLater(list, function () {
      return !!GT4.cache.games;
    });
    return GT4.games.list().then(function (view) {
      cancelLoading();
      if (GT4.sameData(GT4.cache.games, view)) {
        return;
      }
      // Focus on a card stays in the list when the list is drawn again.
      var hadFocus = list.contains(document.activeElement);
      paint(view);
      if (hadFocus && firstButton) {
        firstButton.focus({ preventScroll: true });
      }
    }, function (err) {
      cancelLoading();
      GT4.ui.toast(GT4.errorText(err), true);
    });
  };
})(window);
