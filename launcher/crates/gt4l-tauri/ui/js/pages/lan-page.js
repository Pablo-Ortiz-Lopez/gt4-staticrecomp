/*
 * Fork: Settings > LAN, the LAN races between PCs (docs/fork/LAN.md). Under the LAN races switch (drawn by settings.js):
 *   - how the PCs find each other: the same network by itself; PCs in different homes through any private network (a
 *     VPN) that links them: Tailscale is read by the launcher, any other (WireGuard, ZeroTier, Radmin VPN...) needs the
 *     other PCs' addresses under Other PCs;
 *   - This PC: its addresses and the adapter of each, to tell the others which one to add;
 *   - Tailscale: installed or not, running or not, the tailnet's online PCs;
 *   - Other PCs: the addresses given by hand, Add and Remove.
 * Commands: lan_status, lan_peer_add, lan_peer_remove.
 */
(function (root) {
  "use strict";
  var GT4 = (root.GT4 = root.GT4 || {});
  var h = GT4.ui.h;

  function section(title, children) {
    return h("section", { class: "settings-section lan-section" }, [h("h2", { class: "section-head", text: title })].concat(children));
  }

  function plainRow(key, value, control) {
    return h("div", { class: "row lan-row" }, [
      h("div", { class: "k" }, [h("span", { text: key })]),
      h("div", { class: "ctl" }, control ? [h("span", { class: "val", text: value }), control] : [h("span", { class: "val", text: value })])
    ]);
  }

  // The panel element is made once per tab and drawn again in place, so a redraw of the switch keeps it.
  GT4.lanPanel = function () {
    var panel = h("div", { class: "lan-panel" });
    var input = h("input", { class: "ra-input lan-input", type: "text", spellcheck: "false", autocomplete: "off", placeholder: GT4.t("lan.peer_placeholder") });

    function act(call) {
      return call.then(paint, function (err) {
        GT4.ui.toast(GT4.errorText(err), true);
      });
    }

    function add() {
      var text = input.value.trim();
      if (!text) {
        input.focus();
        return;
      }
      GT4.backend.call("lan_peer_add", { address: text }).then(function (view) {
        input.value = "";
        GT4.ui.toast(GT4.t("lan.peer_added", { address: text }));
        paint(view);
      }, function (err) {
        GT4.ui.toast(GT4.errorText(err), true);
      });
    }
    input.addEventListener("keydown", function (event) {
      if (event.key === "Enter") {
        event.preventDefault();
        add();
      }
    });

    function paint(view) {
      GT4.ui.clear(panel);
      panel.appendChild(section(GT4.t("lan.how_title"), [
        h("p", { class: "note", text: GT4.t("lan.same_network") }),
        h("p", { class: "note", text: GT4.t("lan.other_homes") }),
        h("p", { class: "note", text: GT4.t("lan.firewall", { port: view.port }) })
      ]));

      var mine = view.this_pc.map(function (local) {
        return plainRow(local.adapter, local.address);
      });
      panel.appendChild(section(GT4.t("lan.this_pc_title"), [h("p", { class: "note", text: GT4.t("lan.this_pc_note") })]
        .concat(mine.length ? mine : [h("p", { class: "note", text: GT4.t("lan.this_pc_none") })])));

      var tailscale = view.tailscale;
      var state = !tailscale.installed ? "lan.tailscale_missing"
        : !tailscale.running ? "lan.tailscale_stopped"
          : tailscale.peers.length ? "lan.tailscale_found" : "lan.tailscale_none";
      panel.appendChild(section(GT4.t("lan.tailscale_title"), [h("p", { class: "note", text: GT4.t(state) })]
        .concat(tailscale.peers.map(function (peer) {
          return plainRow(peer.name, peer.address);
        }))));

      var given = view.given.map(function (address) {
        return plainRow(address, "", h("button", {
          class: "btn small danger", type: "button",
          on: {
            click: function () {
              act(GT4.backend.call("lan_peer_remove", { address: address }));
            }
          }
        }, GT4.t("common.remove")));
      });
      panel.appendChild(section(GT4.t("lan.given_title"), [h("p", { class: "note", text: GT4.t("lan.given_note") })]
        .concat(given.length ? given : [h("p", { class: "note", text: GT4.t("lan.given_none") })])
        .concat([h("div", { class: "advanced-foot lan-add" }, [
          input,
          h("button", { class: "btn small", type: "button", on: { click: add } }, GT4.t("lan.peer_add")),
          h("button", {
            class: "btn small", type: "button",
            on: {
              click: function () {
                act(GT4.backend.call("lan_status", {}));
              }
            }
          }, GT4.t("lan.refresh"))
        ])])));
    }

    panel.appendChild(h("p", { class: "note", text: GT4.t("lan.reading") }));
    act(GT4.backend.call("lan_status", {}));
    return panel;
  };
})(window);
