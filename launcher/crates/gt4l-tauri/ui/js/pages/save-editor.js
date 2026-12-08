/*
 * Fork: the save editor, at the foot of the Saves tab (GT4.saveEditor.mount, called by library.js). It edits the active
 * save of the shown game in place (no export/import by hand):
 *   save_editor_info({game})                    -> {game, game_name, available, locked, save: <the editor's view> | null}
 *   save_editor_apply({game, changes})          -> the same view, read again after the edit
 *   save_editor_export_region({game, target})   -> {folder, type...} | null (cancelled): a converted copy in a picked folder
 * The editor's view (`gt4save::folder::info`) has the summary values plus the sections profile, options, events, garage,
 * current_car, presents, used_car, catalog and enums. The Rust side runs the editor on a temporary copy, checks the
 * result and keeps the previous copy in Active/.replaced. Nothing is written while a game runs (`locked`).
 */
(function (root) {
  "use strict";
  var GT4 = (root.GT4 = root.GT4 || {});
  var h = GT4.ui.h;

  var MAX_MONEY = 999999999;
  var MAX_DAY = 2921;
  var SECTIONS = ["summary", "profile", "events", "garage", "car", "presents", "used", "options", "region"];
  var REGIONS = ["GT4_US", "GT4_EU", "GT4_JP", "GT4_KR", "GT4O_US", "GT4O_JP"];
  var PICKER_LIMIT = 30;

  var page = { section: "summary", eventsFilter: "", eventsOpen: {}, eventsRaw: false, carSheet: 0, garageFilter: "", dirty: false };

  function call(command, args) {
    return GT4.backend.call(command, args);
  }

  function number(value) {
    return Number(value || 0).toLocaleString(GT4.locale ? GT4.locale() : undefined);
  }

  function row(label, value) {
    return h("div", { class: "row" }, [h("div", { class: "k", text: label }), h("div", { class: "v", text: value })]);
  }

  function field(label, input) {
    return h("label", { class: "ra-field" }, [h("span", { class: "ra-field-label", text: label }), input]);
  }

  function numberInput(value, min, max, step) {
    return h("input", {
      class: "ra-input",
      type: "number",
      min: String(min),
      max: String(max),
      step: String(step || 1),
      value: String(value)
    });
  }

  function textInput(value, maxLength) {
    return h("input", { class: "ra-input", type: "text", maxlength: String(maxLength), value: value || "" });
  }

  function selectInput(options, current) {
    return h("select", { class: "ed-select" }, options.map(function (option) {
      return h("option", { value: option.value, selected: option.value === current ? true : null, text: option.text });
    }));
  }

  function button(label, onClick, extra, key) {
    return h("button", {
      class: "btn small" + (extra ? " " + extra : ""),
      type: "button",
      data: key ? { key: key } : {},
      on: { click: onClick }
    }, label);
  }

  function sectionHead(text) {
    return h("h2", { class: "section-head", text: text });
  }

  function whole(value, min, max) {
    var n = Number(value);
    return Number.isInteger(n) && n >= min && n <= max ? n : null;
  }

  // Event results: _1.._8 are places, the rest have names.
  function resultText(name) {
    var place = /^_(\d)$/.exec(name);
    return place ? GT4.t("editor.place", { ordinal: GT4.t("editor.ordinal." + place[1]) }) : GT4.t("editor.result." + name);
  }

  // A part of the editor is drawn again (a section, an event list): the control that had the focus is found again by its
  // `data-key` and keeps it, and the view keeps its place (owner, 2026-12-08: opening a category lost the focus, so the
  // next key or pad press started again from the top of the Saves tab and the view jumped there).
  function scrollerOf(node) {
    return node.closest ? node.closest(".content") : null;
  }
  function keepPlace(anchor, run) {
    var active = document.activeElement;
    var key = active && active.getAttribute ? active.getAttribute("data-key") : null;
    var scroller = scrollerOf(anchor);
    var top = scroller ? scroller.scrollTop : 0;
    run();
    if (scroller && scroller.scrollTop !== top) {
      scroller.scrollTop = top;
    }
    if (key) {
      var again = document.querySelector('[data-key="' + key.replace(/["\\]/g, "\\$&") + '"]');
      if (again && again !== document.activeElement) {
        again.focus({ preventScroll: true });
      }
    }
  }

  function humanize(name) {
    var text = String(name).replace(/^Susp_/, "").replace(/_/g, " ").replace(/([a-z])([A-Z0-9])/g, "$1 $2");
    return text.charAt(0).toUpperCase() + text.slice(1);
  }

  /* ------------------------------------------------------------------------------------------------------------- */

  function draw(content, view) {
    GT4.ui.clear(content);
    content.appendChild(h("h2", { class: "section-head", text: GT4.t("tab.editor") }));
    content.appendChild(h("p", { class: "note", text: GT4.t("editor.note", { game: view.game_name || "" }) }));
    if (!view.available) {
      content.appendChild(h("div", { class: "placeholder" }, [
        h("h2", { text: GT4.t("editor.missing_title") }),
        h("p", { text: GT4.t("editor.missing_text") })
      ]));
      return;
    }
    if (!view.save) {
      content.appendChild(h("div", { class: "placeholder" }, [
        h("h2", { text: GT4.t("editor.no_save_title") }),
        h("p", { text: GT4.t("editor.no_save_text") })
      ]));
      return;
    }
    if (view.locked) {
      content.appendChild(h("p", { class: "note is-warning", text: GT4.t("editor.locked") }));
    }

    var nav = h("div", { class: "ed-nav", role: "tablist" }, SECTIONS.map(function (id) {
      return h("button", {
        class: "btn small" + (page.section === id ? " primary" : ""),
        type: "button",
        role: "tab",
        "aria-selected": page.section === id ? "true" : "false",
        data: { focusable: "1", key: "nav:" + id },
        on: {
          click: function () {
            if (id === page.section) {
              return;
            }
            var go = function () {
              page.section = id;
              page.dirty = false;
              showSection(content, view);
            };
            // Changes not saved yet are lost with the section: ask first.
            if (page.dirty) {
              confirmThen(GT4.t("editor.discard_title"), GT4.t("editor.discard_text"), true, go);
            } else {
              go();
            }
          }
        }
      }, GT4.t("editor.section." + id));
    }));
    content.appendChild(nav);

    var body = h("div", { class: "ed-body" + (view.locked ? " is-locked" : "") });
    content.appendChild(body);
    // Any edit in the section marks it as having changes to save (search boxes and view toggles are `data-transient`).
    function markDirty(event) {
      if (!event.target.closest || !event.target.closest("[data-transient]")) {
        page.dirty = true;
      }
    }
    body.addEventListener("input", markDirty);
    body.addEventListener("change", markDirty);
    var ctx = {
      view: view,
      save: view.save,
      body: body,
      content: content,
      apply: function (changes, statusNode) {
        if (!Object.keys(changes).length) {
          GT4.ui.toast(GT4.t("editor.nothing_changed"));
          return Promise.resolve(null);
        }
        if (statusNode) {
          statusNode.textContent = GT4.t("editor.saving");
        }
        content.classList.add("is-busy");
        return call("save_editor_apply", { game: view.game, changes: changes }).then(function (next) {
          content.classList.remove("is-busy");
          GT4.ui.toast(GT4.t("editor.saved"));
          page.dirty = false;
          keepPlace(content, function () { draw(content, next); });
          return next;
        }, function (err) {
          content.classList.remove("is-busy");
          if (statusNode) {
            statusNode.textContent = GT4.errorText(err);
          } else {
            GT4.ui.toast(GT4.errorText(err), true);
          }
          return null;
        });
      }
    };
    var renderers = {
      summary: renderSummary,
      profile: renderProfile,
      events: renderEvents,
      garage: renderGarage,
      car: renderCar,
      presents: renderPresents,
      used: renderUsedCars,
      options: renderOptions,
      region: renderRegion
    };
    renderers[page.section](ctx);
    if (view.locked) {
      Array.prototype.forEach.call(body.querySelectorAll("input, select, button"), function (control) {
        control.disabled = true;
      });
    }
    content.appendChild(h("p", { class: "note ed-backup-note", text: GT4.t("editor.backup_note") }));
  }

  // Another section: drawn again with the section buttons left where they were on screen (a shorter section would
  // otherwise pull the view up or down), and the focus on the button that was pressed.
  function showSection(content, view) {
    var nav = content.querySelector(".ed-nav");
    var scroller = scrollerOf(content);
    var before = nav && scroller ? nav.getBoundingClientRect().top : null;
    keepPlace(content, function () { draw(content, view); });
    var after = content.querySelector(".ed-nav");
    if (before !== null && after) {
      scroller.scrollTop += after.getBoundingClientRect().top - before;
    }
  }

  /** A save bar: one button that sends what `collect()` returns (null = a value is wrong, already reported). */
  function saveBar(ctx, collect, extra) {
    var status = h("p", { class: "ra-login-error", role: "status" });
    var saveButton = h("button", {
      class: "btn primary",
      type: "button",
      data: { key: "save" },
      on: {
        click: function () {
          status.textContent = "";
          var changes = collect(status);
          if (changes) {
            ctx.apply(changes, status);
          }
        }
      }
    }, GT4.t("editor.save_button"));
    return h("div", { class: "ed-savebar" }, [h("div", { class: "ed-actions" }, [saveButton].concat(extra || [])), status]);
  }

  /* Summary: money and day, the most used changes. ------------------------------------------------------------- */

  function renderSummary(ctx) {
    var save = ctx.save;
    var body = ctx.body;
    body.appendChild(sectionHead(GT4.t("editor.summary")));
    body.appendChild(row(GT4.t("editor.player"), save.user_name || "-"));
    body.appendChild(row(GT4.t("editor.money"), number(save.money) + " Cr."));
    body.appendChild(row(GT4.t("editor.day"), GT4.t("editor.day_value", { day: save.day, week: Math.floor(save.day / 7), date: save.date })));
    body.appendChild(row(GT4.t("editor.cars"), number(save.cars)));
    body.appendChild(row(GT4.t("editor.prize_money"), number(save.total_prize_money) + " Cr."));
    body.appendChild(row(GT4.t("editor.aspec_distance"), number(Math.round((save.aspec_distance_m || 0) / 1000)) + " km"));
    if (save.current_car) {
      body.appendChild(row(GT4.t("editor.current_car"), save.current_car.name));
    }

    body.appendChild(sectionHead(GT4.t("editor.change")));
    var money = numberInput(save.money, 0, MAX_MONEY);
    var day = numberInput(save.day, 0, MAX_DAY);
    body.appendChild(h("div", { class: "ra-form" }, [
      field(GT4.t("editor.money"), money),
      field(GT4.t("editor.day_field"), day)
    ]));
    body.appendChild(saveBar(ctx, function (status) {
      var m = whole(money.value, 0, MAX_MONEY);
      var d = whole(day.value, 0, MAX_DAY);
      if (m === null) {
        status.textContent = GT4.t("editor.bad_money", { max: number(MAX_MONEY) });
        return null;
      }
      if (d === null) {
        status.textContent = GT4.t("editor.bad_day", { max: MAX_DAY });
        return null;
      }
      var changes = {};
      if (m !== save.money) changes.money = m;
      if (d !== save.day) changes.day = d;
      return changes;
    }, [button(GT4.t("editor.add_million"), function () {
      ctx.apply({ money: Math.min(MAX_MONEY, save.money + 1000000) });
    })]));
  }

  /* Profile: the editor's Main tab. --------------------------------------------------------------------------- */

  function renderProfile(ctx) {
    var p = ctx.save.profile;
    var body = ctx.body;
    body.appendChild(sectionHead(GT4.t("editor.section.profile")));
    var name = textInput(p.user_name, 31);
    var prize = numberInput(p.total_prize_money, 0, 999999999999);
    var prizeCars = numberInput(p.total_prize_cars, 0, 100000);
    var aspec = numberInput(Math.round(p.aspec_distance_m / 1000), 0, 1000000000);
    var bspec = numberInput(Math.round(p.bspec_distance_m / 1000), 0, 1000000000);
    var gt3 = selectInput([{ value: "false", text: GT4.t("settings.off") }, { value: "true", text: GT4.t("settings.on") }], String(p.withdrawn_gt3));
    var gt4p = selectInput([{ value: "false", text: GT4.t("settings.off") }, { value: "true", text: GT4.t("settings.on") }], String(p.withdrawn_gt4p));
    body.appendChild(h("div", { class: "ra-form" }, [
      field(GT4.t("editor.player"), name),
      field(GT4.t("editor.prize_money"), prize),
      field(GT4.t("editor.prize_cars"), prizeCars),
      field(GT4.t("editor.aspec_km"), aspec),
      field(GT4.t("editor.bspec_km"), bspec),
      field(GT4.t("editor.withdrawn_gt3"), gt3),
      field(GT4.t("editor.withdrawn_gt4p"), gt4p)
    ]));
    body.appendChild(saveBar(ctx, function (status) {
      var changes = {};
      var text = name.value.trim();
      if (!/^[\x20-\x7e]{1,31}$/.test(text)) {
        status.textContent = GT4.t("editor.bad_name");
        return null;
      }
      if (text !== p.user_name) changes.user_name = text;
      var numbers = [
        ["total_prize_money", prize, 999999999999, 1],
        ["total_prize_cars", prizeCars, 100000, 1],
        ["aspec_distance_m", aspec, 1000000000, 1000],
        ["bspec_distance_m", bspec, 1000000000, 1000]
      ];
      for (var i = 0; i < numbers.length; i++) {
        var item = numbers[i];
        var n = whole(item[1].value, 0, item[2]);
        if (n === null) {
          status.textContent = GT4.t("editor.bad_number");
          return null;
        }
        // Distances are edited in km: a value left as shown keeps the exact metres.
        var shown = item[3] === 1 ? p[item[0]] : Math.round(p[item[0]] / item[3]);
        if (n !== shown) changes[item[0]] = n * item[3];
      }
      if ((gt3.value === "true") !== p.withdrawn_gt3) changes.withdrawn_gt3 = gt3.value === "true";
      if ((gt4p.value === "true") !== p.withdrawn_gt4p) changes.withdrawn_gt4p = gt4p.value === "true";
      return Object.keys(changes).length ? { profile: changes } : {};
    }));
  }

  /* Events and licenses: the editor's Events tab, with its category actions. ----------------------------------- */

  function categoryKind(category) {
    var first = category.events[0] && category.events[0].label;
    if (!first) return "event";
    if (/^l0m/.test(first)) return "mission";
    if (/^l/.test(first)) return "license";
    return "event";
  }

  // The same values the editor's category menu writes.
  var ACTIONS = {
    complete_event: { type: "Event", result: "_1", license: "_1", current: "_1" },
    complete_license: { type: "License", result: "gold", license: "gold", current: "none" },
    complete_mission: { type: "Mission", result: "_1", license: "_1", current: "none", score: 250 },
    reset: { type: "None", result: "none", license: "none", current: "none", score: 0 },
    reset_keep_points: { result: "none", license: "none", current: "none" }
  };

  // Owner, 2026-12-07: one Result per event, with the values its kind can have, instead of the record's four fields. The
  // value chosen is written the way the category buttons write it (`ACTIONS`); "Show all fields" brings the four back.
  var SIMPLE_RESULTS = {
    license: ["none", "gold", "silver", "bronze"],
    mission: ["none", "_1"],
    event: ["none", "_1", "_2", "_3", "_4", "_5", "_6", "_7", "_8"]
  };
  function simpleChange(kind, value) {
    if (value === "none") {
      return { type: "None", result: "none", license: "none", current: "none" };
    }
    if (kind === "license") {
      return { type: "License", result: value, license: value, current: "none" };
    }
    if (kind === "mission") {
      return { type: "Mission", result: value, license: value, current: "none" };
    }
    return { type: "Event", result: value, license: value, current: value };
  }
  function simpleText(kind, value) {
    return kind === "mission" && value === "_1" ? GT4.t("editor.result.mission_done") : resultText(value);
  }

  function isDone(event) {
    return event.result !== "none";
  }

  function renderEvents(ctx) {
    var save = ctx.save;
    var body = ctx.body;
    var pending = {}; // index -> {field: value}
    var enums = save.enums;

    function stage(index, values) {
      page.dirty = true;
      pending[index] = Object.assign(pending[index] || {}, values);
      counter.textContent = GT4.t("editor.pending", { n: Object.keys(pending).length });
    }

    var filter = h("input", { class: "ra-input", type: "search", placeholder: GT4.t("editor.filter_events"), value: page.eventsFilter, data: { transient: "1", key: "events-filter" } });
    var counter = h("span", { class: "hint-text" });
    var raw = h("input", { type: "checkbox", class: "ed-check", checked: page.eventsRaw, data: { transient: "1", key: "events-raw" } });
    raw.addEventListener("change", function () {
      page.eventsRaw = raw.checked;
      refresh();
    });
    body.appendChild(sectionHead(GT4.t("editor.section.events")));
    body.appendChild(h("p", { class: "note", text: GT4.t("editor.events_note") }));
    body.appendChild(h("div", { class: "ed-toolbar" }, [
      filter,
      counter,
      h("label", { class: "ed-raw-toggle" }, [raw, h("span", { text: GT4.t("editor.events_all_fields") })])
    ]));
    var list = h("div", { class: "ed-list" });
    body.appendChild(list);
    body.appendChild(saveBar(ctx, function () {
      var events = Object.keys(pending).map(function (index) {
        return Object.assign({ index: Number(index) }, pending[index]);
      });
      return events.length ? { events: events } : {};
    }));

    function eventRow(event, kind) {
      var current = Object.assign({}, event, pending[event.index] || {});
      function enumSelect(fieldName, names, label) {
        var select = selectInput(names.map(function (name) {
          return { value: name, text: label(name) };
        }), current[fieldName]);
        select.setAttribute("aria-label", GT4.t("editor.event_field." + fieldName));
        select.setAttribute("data-key", "event:" + event.index + ":" + fieldName);
        select.addEventListener("change", function () {
          var change = {};
          change[fieldName] = select.value;
          stage(event.index, change);
        });
        return select;
      }
      var score = numberInput(current.score, 0, 255);
      score.classList.add("ed-small");
      score.setAttribute("aria-label", GT4.t("editor.event_field.score"));
      score.setAttribute("data-key", "event:" + event.index + ":score");
      score.addEventListener("change", function () {
        var n = whole(score.value, 0, 255);
        if (n !== null) stage(event.index, { score: n });
      });
      // One line per event, in the columns of `eventHeader` (owner, 2026-12-07: the controls had no names). The course
      // comes first and readable; the event's code after it, faint.
      var name = h("div", { class: "ed-event-name" }, [
        h("span", { class: "ed-event-course", text: event.course ? humanize(event.course) : event.label }),
        event.course ? h("span", { class: "ed-event-code", text: event.label }) : null
      ]);
      if (!page.eventsRaw) {
        var shown = current.result;
        var values = SIMPLE_RESULTS[kind].slice();
        if (values.indexOf(shown) < 0) {
          values.push(shown); // a value the save has that the list does not offer is still shown as it is
        }
        var result = selectInput(values.map(function (value) {
          return { value: value, text: simpleText(kind, value) };
        }), shown);
        result.setAttribute("aria-label", GT4.t("editor.col.result"));
        result.setAttribute("data-key", "event:" + event.index + ":simple");
        result.addEventListener("change", function () {
          stage(event.index, simpleChange(kind, result.value));
        });
        return h("div", { class: "ed-event is-simple" + (kind === "license" ? " no-points" : "") },
          [name, result].concat(kind === "license" ? [] : [score]));
      }
      return h("div", { class: "ed-event" }, [
        name,
        enumSelect("type", enums.event_type, function (n) { return GT4.t("editor.event_type." + n); }),
        enumSelect("result", enums.result, resultText),
        enumSelect("current", enums.result, resultText),
        enumSelect("license", enums.result, resultText),
        score
      ]);
    }

    function eventHeader(kind) {
      if (!page.eventsRaw) {
        return h("div", { class: "ed-event ed-event-head is-simple" + (kind === "license" ? " no-points" : ""), "aria-hidden": "true" }, [
          h("span", { text: GT4.t("editor.col.event") }),
          h("span", { text: GT4.t("editor.col.result") }),
          kind === "license" ? null : h("span", { text: GT4.t("editor.col.score") })
        ]);
      }
      return h("div", { class: "ed-event ed-event-head", "aria-hidden": "true" }, [
        h("span", { text: GT4.t("editor.col.event") }),
        h("span", { text: GT4.t("editor.event_field.type") }),
        h("span", { text: GT4.t("editor.event_field.result") }),
        h("span", { text: GT4.t("editor.event_field.current") }),
        h("span", { text: GT4.t("editor.col.license") }),
        h("span", { text: GT4.t("editor.col.score") })
      ]);
    }

    function categoryNode(category) {
      var kind = categoryKind(category);
      var done = category.events.filter(isDone).length;
      var open = !!page.eventsOpen[category.name];
      var completeAction = kind === "license" ? "complete_license" : kind === "mission" ? "complete_mission" : "complete_event";
      function stageAll(action) {
        category.events.forEach(function (event) {
          stage(event.index, ACTIONS[action]);
        });
        page.eventsOpen[category.name] = true;
        refresh();
      }
      var node = h("div", { class: "ed-category" }, [
        h("div", { class: "row" }, [
          h("div", { class: "k" }, [
            h("button", {
              class: "ed-disclosure",
              type: "button",
              "aria-expanded": open ? "true" : "false",
              data: { key: "category:" + category.name },
              on: {
                click: function () {
                  page.eventsOpen[category.name] = !open;
                  refresh();
                }
              }
            }, (open ? "▾ " : "▸ ") + category.name),
            h("span", { class: "hint-text", text: GT4.t("editor.done_of", { done: done, total: category.events.length }) })
          ]),
          h("div", { class: "ctl buttons" }, [
            button(GT4.t("editor.action." + completeAction), function () { stageAll(completeAction); }, "", "category:" + category.name + ":complete"),
            button(GT4.t("editor.action.reset"), function () { stageAll("reset"); }, "", "category:" + category.name + ":reset"),
            button(GT4.t("editor.action.reset_keep_points"), function () { stageAll("reset_keep_points"); }, "", "category:" + category.name + ":reset_keep_points")
          ])
        ])
      ]);
      if (open) {
        node.appendChild(eventHeader(kind));
        category.events.forEach(function (event) {
          node.appendChild(eventRow(event, kind));
        });
      }
      return node;
    }

    function refresh() {
      keepPlace(list, function () {
        GT4.ui.clear(list);
        var text = page.eventsFilter.toLowerCase();
        save.events.filter(function (category) {
          return category.events.length && (!text || category.name.toLowerCase().indexOf(text) >= 0 ||
            category.events.some(function (e) {
              return e.label.toLowerCase().indexOf(text) >= 0 || String(e.course || "").toLowerCase().indexOf(text) >= 0;
            }));
        }).forEach(function (category) {
          list.appendChild(categoryNode(category));
        });
      });
    }
    filter.addEventListener("input", function () {
      page.eventsFilter = filter.value;
      refresh();
    });
    counter.textContent = GT4.t("editor.pending", { n: 0 });
    refresh();
  }

  /* Garage: the editor's Garage tab and car picker. ----------------------------------------------------------- */

  function swatch(color) {
    var dot = h("span", { class: "ed-swatch", "aria-hidden": "true" });
    if (color) dot.style.background = color;
    return dot;
  }

  function confirmThen(title, text, danger, run) {
    GT4.ui.openDialog({
      title: title,
      text: text,
      buttons: [
        { label: GT4.t("common.cancel"), primary: !danger },
        { label: GT4.t("editor.confirm"), danger: danger, primary: !!danger ? false : true, run: run }
      ]
    });
  }

  function renderGarage(ctx) {
    var save = ctx.save;
    var garage = save.garage;
    var body = ctx.body;
    body.appendChild(sectionHead(GT4.t("editor.garage_count", { count: garage.count, max: garage.max })));
    garage.cars.forEach(function (car) {
      var hints = [GT4.t("editor.slot", { slot: car.slot })];
      if (car.slot === garage.riding) hints.push(GT4.t("editor.riding"));
      if (!car.has_data) hints.push(GT4.t("editor.new_car"));
      body.appendChild(h("div", { class: "row" }, [
        h("div", { class: "k" }, [swatch(car.color), h("span", { text: car.name }), h("span", { class: "hint-text", text: hints.join(" · ") })]),
        h("div", { class: "ctl" }, [
          button(GT4.t("editor.remove"), function () {
            confirmThen(GT4.t("editor.remove_title"), GT4.t("editor.remove_text", { name: car.name }), true, function () {
              ctx.apply({ garage: { remove: [car.slot] } });
            });
          }, "danger")
        ])
      ]));
    });
    if (!garage.cars.length) {
      body.appendChild(h("p", { class: "note", text: GT4.t("editor.garage_empty") }));
    }

    body.appendChild(sectionHead(GT4.t("editor.add_car")));
    var search = h("input", { class: "ra-input", type: "search", placeholder: GT4.t("editor.filter_cars"), value: page.garageFilter, data: { transient: "1", key: "garage-filter" } });
    var results = h("div", { class: "ed-list" });
    var full = garage.count >= garage.max;
    body.appendChild(h("div", { class: "ed-toolbar" }, [search]));
    body.appendChild(results);

    function refresh() {
      GT4.ui.clear(results);
      var text = page.garageFilter.toLowerCase().trim();
      if (!text) {
        results.appendChild(h("p", { class: "note", text: GT4.t("editor.filter_cars_hint", { n: number(save.catalog.length) }) }));
        return;
      }
      var matches = save.catalog.filter(function (car) {
        return car.name.toLowerCase().indexOf(text) >= 0 || car.label.toLowerCase().indexOf(text) >= 0;
      });
      matches.slice(0, PICKER_LIMIT).forEach(function (car) {
        var variations = car.variations.length ? car.variations : [{ name: "", color: null }];
        var dot = swatch(variations[0].color);
        var variation = selectInput(variations.map(function (v, i) {
          return { value: String(i), text: v.name || GT4.t("editor.color_n", { n: i + 1 }) };
        }), "0");
        variation.setAttribute("aria-label", GT4.t("editor.color"));
        variation.setAttribute("data-transient", "1");
        variation.addEventListener("change", function () {
          dot.style.background = variations[Number(variation.value)].color || "";
        });
        var add = button(GT4.t("editor.add"), function () {
          ctx.apply({ garage: { add: [{ code: car.code, variation: Number(variation.value) }] } });
        });
        add.disabled = full;
        results.appendChild(h("div", { class: "row" }, [
          h("div", { class: "k" }, [dot, h("span", { text: car.name })]),
          h("div", { class: "ctl wide" }, [variation, add])
        ]));
      });
      if (matches.length > PICKER_LIMIT) {
        results.appendChild(h("p", { class: "note", text: GT4.t("editor.more_matches", { n: matches.length - PICKER_LIMIT }) }));
      } else if (!matches.length) {
        results.appendChild(h("p", { class: "note", text: GT4.t("editor.no_matches") }));
      }
    }
    search.addEventListener("input", function () {
      page.garageFilter = search.value;
      refresh();
    });
    refresh();

    body.appendChild(sectionHead(GT4.t("editor.garage_tools")));
    body.appendChild(h("div", { class: "ed-actions" }, [
      button(GT4.t("editor.add_all_missing"), function () {
        confirmThen(GT4.t("editor.add_all_missing"), GT4.t("editor.add_all_missing_text"), false, function () {
          ctx.apply({ garage: { add_all_missing: true } });
        });
      }),
      button(GT4.t("editor.wipe"), function () {
        confirmThen(GT4.t("editor.wipe"), GT4.t("editor.wipe_text"), true, function () {
          ctx.apply({ garage: { wipe: true } });
        });
      }, "danger")
    ]));
  }

  /* Current car: the editor's car window (condition and the three setting sheets). ----------------------------- */

  var SHEET_GROUPS = [
    { id: "parts", test: function (name) { return /^(CarCode|TunedCarCode|Variation|Brake|BrakeController|Chassis|Engine|Drivetrain|Gear|Suspension|LSD|FrontTire|RearTire|Steer|Lightweight|RacingModify|Portpolish|EngineBalance|Displacement|Computer|Natune|TurbineKit|Flywheel|Clutch|PropellerShaft|Muffler|Intercooler|ASCC|TCSC|Wheel|NOS|Wing|SuperCharger)$/.test(name); } },
    { id: "gears", test: function (name) { return /^(Gear|FinalGear|LastFinalGear|MaxSpeed)/.test(name); } },
    { id: "suspension", test: function (name) { return /^(Susp_|leverRatio)/.test(name); } },
    { id: "lsd", test: function (name) { return /^LSDParam_/.test(name); } },
    { id: "turbo", test: function (name) { return /^Turbo_/.test(name); } },
    { id: "power", test: function (name) { return /Multiplier$/.test(name); } },
    { id: "other", test: function () { return true; } }
  ];

  function renderCar(ctx) {
    var car = ctx.save.current_car;
    var body = ctx.body;
    if (!car) {
      body.appendChild(h("p", { class: "note", text: GT4.t("editor.no_current_car") }));
      return;
    }
    body.appendChild(sectionHead(car.name));
    body.appendChild(h("p", { class: "note", text: GT4.t("editor.car_note") }));

    var statusInputs = {};
    var statusFields = [
      ["odometer", 0, 4294967295, 1],
      ["engine_life", 0, 1000000000, "any"],
      ["oil_life", 0, 1000000000, "any"],
      ["dirtiness", 0, 1000000000, "any"],
      ["body_life", 0, 1000000000, "any"],
      ["everlasting", 0, 255, 1]
    ];
    body.appendChild(h("h2", { class: "section-head", text: GT4.t("editor.car_condition") }));
    body.appendChild(h("div", { class: "ed-grid" }, statusFields.map(function (f) {
      statusInputs[f[0]] = numberInput(car.status[f[0]], f[1], f[2], f[3]);
      return field(GT4.t("editor.status." + f[0]), statusInputs[f[0]]);
    })));

    var sheetPending = [{}, {}, {}];
    var sheetNav = h("div", { class: "ed-nav" }, car.sheets.map(function (sheet, i) {
      return button(GT4.t("editor.sheet", { n: i + 1 }), function () {
        page.carSheet = i;
        drawSheet();
        Array.prototype.forEach.call(sheetNav.children, function (b, j) { b.classList.toggle("primary", j === i); });
      }, i === page.carSheet ? "primary" : "");
    }));
    body.appendChild(h("h2", { class: "section-head", text: GT4.t("editor.car_settings") }));
    body.appendChild(sheetNav);
    var sheetBox = h("div");
    body.appendChild(sheetBox);

    function drawSheet() {
      GT4.ui.clear(sheetBox);
      var sheet = car.sheets[page.carSheet];
      var groups = {};
      (car.sheet_fields || Object.keys(sheet)).forEach(function (name) {
        var group = SHEET_GROUPS.filter(function (g) { return g.test(name); })[0].id;
        (groups[group] = groups[group] || []).push(name);
      });
      SHEET_GROUPS.forEach(function (group) {
        if (!groups[group.id]) return;
        sheetBox.appendChild(h("h3", { class: "ed-subhead", text: GT4.t("editor.group." + group.id) }));
        sheetBox.appendChild(h("div", { class: "ed-grid" }, groups[group.id].map(function (name) {
          var pending = sheetPending[page.carSheet];
          var value = Object.prototype.hasOwnProperty.call(pending, name) ? pending[name] : sheet[name];
          var input = numberInput(value, -32768, 2147483647);
          input.addEventListener("change", function () {
            var n = Number(input.value);
            if (Number.isInteger(n)) {
              if (n === sheet[name]) delete pending[name]; else pending[name] = n;
            }
          });
          return field(humanize(name), input);
        })));
      });
    }
    drawSheet();

    body.appendChild(saveBar(ctx, function (status) {
      var changes = {};
      var statusChanges = {};
      for (var i = 0; i < statusFields.length; i++) {
        var f = statusFields[i];
        var n = Number(statusInputs[f[0]].value);
        if (!isFinite(n) || n < f[1] || n > f[2] || (f[3] === 1 && !Number.isInteger(n))) {
          status.textContent = GT4.t("editor.bad_number");
          return null;
        }
        if (n !== car.status[f[0]]) statusChanges[f[0]] = n;
      }
      if (Object.keys(statusChanges).length) changes.status = statusChanges;
      if (sheetPending.some(function (p) { return Object.keys(p).length; })) changes.sheets = sheetPending;
      return Object.keys(changes).length ? { current_car: changes } : {};
    }));
  }

  /* Presents / unlocks. ---------------------------------------------------------------------------------------- */

  function checkRow(label, hint, checked, onChange) {
    var box = h("input", { type: "checkbox", class: "ed-check", checked: checked ? true : null });
    box.addEventListener("change", function () { onChange(box.checked); });
    return h("label", { class: "row ed-check-row" }, [
      h("div", { class: "k" }, [h("span", { text: label }), hint ? h("span", { class: "hint-text", text: hint }) : null]),
      h("div", { class: "ctl" }, [box])
    ]);
  }

  function renderPresents(ctx) {
    var presents = ctx.save.presents;
    var body = ctx.body;
    var pending = {};
    var byName = {};
    ctx.save.catalog.forEach(function (car) { byName[car.label] = car.name; });
    function list(title, items, withCar) {
      body.appendChild(sectionHead(title));
      items.forEach(function (item) {
        body.appendChild(checkRow(item.name, withCar ? byName[item.label] || item.label : null, item.unlocked, function (on) {
          if (on === item.unlocked) delete pending[item.index]; else pending[item.index] = on;
        }));
      });
    }
    body.appendChild(h("p", { class: "note", text: GT4.t("editor.presents_note") }));
    list(GT4.t("editor.present_cars"), presents.cars, true);
    list(GT4.t("editor.present_courses"), presents.courses, false);
    // The save bar after the lists, so it stays at the foot of the view while they scroll (`.ed-savebar`).
    body.appendChild(saveBar(ctx, function () {
      return Object.keys(pending).length ? { presents: pending } : {};
    }));
  }

  /* Used car dealership. ------------------------------------------------------------------------------------- */

  function renderUsedCars(ctx) {
    var used = ctx.save.used_car;
    var body = ctx.body;
    var pending = {};
    var week = numberInput(used.week, 0, Math.max(0, used.weeks - 1));
    body.appendChild(sectionHead(GT4.t("editor.section.used")));
    body.appendChild(h("p", { class: "note", text: GT4.t("editor.used_note") }));
    body.appendChild(h("div", { class: "ra-form" }, [field(GT4.t("editor.used_week", { max: used.weeks - 1 }), week)]));
    var bar = saveBar(ctx, function (status) {
      var changes = {};
      var w = whole(week.value, 0, used.weeks - 1);
      if (w === null) {
        status.textContent = GT4.t("editor.bad_number");
        return null;
      }
      if (w !== used.week) changes.week = w;
      if (Object.keys(pending).length) changes.soldout = pending;
      return Object.keys(changes).length ? { used_car: changes } : {};
    });
    [["eighties", "editor.used_80s"], ["early_nineties", "editor.used_early_90s"], ["late_nineties", "editor.used_late_90s"]].forEach(function (group) {
      var cars = used[group[0]] || [];
      if (!cars.length) return;
      body.appendChild(sectionHead(GT4.t(group[1])));
      cars.forEach(function (car) {
        body.appendChild(checkRow(car.name, GT4.t("editor.sold_out"), car.soldout, function (on) {
          if (on === car.soldout) delete pending[car.index]; else pending[car.index] = on;
        }));
      });
    });
    body.appendChild(bar);
  }

  /* Options: the editor's Option tab (property grid). --------------------------------------------------------- */

  function renderOptions(ctx) {
    var options = ctx.save.options;
    var body = ctx.body;
    var inputs = {};
    body.appendChild(sectionHead(GT4.t("editor.section.options")));
    body.appendChild(h("p", { class: "note", text: GT4.t("editor.options_note") }));
    var bar = saveBar(ctx, function (status) {
      var changes = {};
      for (var i = 0; i < options.length; i++) {
        var option = options[i];
        var input = inputs[option.name];
        var value;
        if (option.kind === "bool") {
          value = input.value === "true";
        } else if (option.kind === "int") {
          value = whole(input.value, -2147483648, 2147483647);
          if (value === null) {
            status.textContent = GT4.t("editor.bad_option", { name: option.name });
            return null;
          }
        } else {
          value = input.value;
        }
        if (value !== option.value) changes[option.name] = value;
      }
      return Object.keys(changes).length ? { options: changes } : {};
    });
    options.forEach(function (option) {
      var input;
      if (option.kind === "bool") {
        input = selectInput([{ value: "false", text: GT4.t("settings.off") }, { value: "true", text: GT4.t("settings.on") }], String(option.value));
      } else if (option.kind === "enum") {
        input = selectInput(option.choices.map(function (c) { return { value: c, text: String(c).replace(/^_/, "") }; }), option.value);
      } else {
        input = numberInput(option.value, -2147483648, 2147483647);
      }
      inputs[option.name] = input;
      body.appendChild(h("div", { class: "row" }, [
        h("div", { class: "k" }, [h("span", { text: humanize(option.name) })]),
        h("div", { class: "ctl" }, [input])
      ]));
    });
    body.appendChild(bar);
  }

  /* Region: the editor's "Save to another region". ------------------------------------------------------------ */

  function renderRegion(ctx) {
    var body = ctx.body;
    var targets = REGIONS.filter(function (r) { return r !== ctx.save.type; });
    body.appendChild(sectionHead(GT4.t("editor.section.region")));
    body.appendChild(row(GT4.t("editor.region_current"), GT4.t("editor.region." + ctx.save.type)));
    body.appendChild(h("p", { class: "note", text: GT4.t("editor.region_note") }));
    var target = selectInput(targets.map(function (r) { return { value: r, text: GT4.t("editor.region." + r) }; }), targets[0]);
    var status = h("p", { class: "ra-login-error", role: "status" });
    body.appendChild(h("div", { class: "ra-form" }, [field(GT4.t("editor.region_target"), target)]));
    body.appendChild(h("div", { class: "ed-actions" }, [button(GT4.t("editor.region_export"), function () {
      var online = function (r) { return r.indexOf("GT4O") === 0; };
      var text = GT4.t("editor.region_warning") + (online(target.value) !== online(ctx.save.type) ? " " + GT4.t("editor.region_warning_online") : "");
      confirmThen(GT4.t("editor.region_export"), text, false, function () {
        status.textContent = "";
        call("save_editor_export_region", { game: ctx.view.game, target: target.value }).then(function (answer) {
          if (answer) {
            GT4.ui.toast(GT4.t("editor.region_done", { folder: answer.folder }));
          }
        }, function (err) {
          status.textContent = GT4.errorText(err);
        });
      });
    })]));
    body.appendChild(status);
  }

  // The editor's own part of the Saves tab: `mount` draws it into `container`; `refresh` reads the active save again (the
  // library calls it when another save becomes the active one).
  var mounted = null;
  function load(container) {
    if (!container.firstChild) {
      container.appendChild(h("p", { class: "loading", text: GT4.t("editor.loading") }));
    }
    return call("save_editor_info", {}).then(function (view) {
      if (mounted === container) {
        draw(container, view);
      }
    }, function (err) {
      if (mounted === container) {
        GT4.ui.clear(container);
        container.appendChild(h("h2", { class: "section-head", text: GT4.t("tab.editor") }));
        container.appendChild(h("p", { class: "loading", text: GT4.errorText(err) }));
      }
    });
  }
  GT4.saveEditor = {
    mount: function (container) {
      mounted = container;
      return load(container);
    },
    refresh: function () {
      if (mounted && document.body.contains(mounted)) {
        load(mounted);
      }
    }
  };
})(window);
