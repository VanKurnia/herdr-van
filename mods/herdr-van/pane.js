// The pane header this layout frames its panes with: { "part": "pane" }. Shows the
// program's icon, the agent's name or the terminal's title, the folder and the agent's
// status; buttons split, zoom and close this pane. A pi pane also carries the toggle
// for its own `pi-changes` panel (mods/herdr-filechanges), a split beside that pane —
// the reason this part exists rather than the stock header. Props: { pane, terminal }.
// Click: focus the pane.

import { View, div, svg } from "gpui-kit";
import { h_flex } from "gpui-base";
import { panes, run, theme, shared, layout } from "herdr";
import { icon, userHome } from "./lib.js";
import { CHANGES } from "./links.js";

// Match the first visible tab frame, including the active child of a stack.
function paneFrame(node) {
  if (!node || node.hidden) return null;
  if (node.content?.tab && node.content.pane) return node.content.pane;
  let children = node.children ?? [];
  if (node.type === "stack") {
    const visible = children.filter(child => !child.hidden);
    children = [visible.find(child => child.id === node.active) ?? visible[0]];
  }
  for (const child of children) {
    const frame = paneFrame(child);
    if (frame) return frame;
  }
  return null;
}

function folder(cwd) {
  if (!cwd) return "";
  const h = userHome().toLowerCase();
  const p = cwd.replace(/\\/g, "/").toLowerCase();
  return p === h ? "~" : p.startsWith(h + "/") ? "~" + cwd.slice(h.length) : cwd;
}

// A mod pane carries no program, so `title` is the mod's own name and there is no icon to
// inherit: the panel this layout opens is named and drawn here instead.
const PANEL = { mod: CHANGES.block, label: CHANGES.label, icon: CHANGES.icon };

// The program's own report first; the key and name are the fallbacks.
function isPi(p) {
  const app = (p.app || (p.program && p.program.key) || "").toLowerCase();
  const name = ((p.program && p.program.name) || "").toLowerCase();
  return app === "pi" || name === "pi";
}

export default class Pane {
  init(cfg) {
    this.cfg = cfg;
    this.hovered = false;
  }

  me() {
    return panes().find((p) => p.pane === this.cfg?.pane);
  }

  button(t, id, name, command, args) {
    return div()
      .id(id)
      .p(3)
      .rounded(4)
      .text_color(t.dim)
      .hover((s) => s.bg(t.hover).text_color(t.foreground))
      .on_click((_e, cx) => {
        cx.stop_propagation();
        run(command, args);
      })
      .child(svg(`mods/herdr-van/icons/${name}.svg`).size(14));
  }

  // The one panel open in this tab, if any. Panes carry no props, so a mod pane is
  // recognised by its mod name; the tab keeps two panels of the same mod apart.
  panel(tab) {
    return panes().find((p) => p.mod === PANEL.mod && p.tab === tab) ?? null;
  }

  // Accented while this tab has its panel. Opens a split pinned to this pane's
  // terminal — that panel closes itself when the terminal goes away (see
  // mods/herdr-filechanges/main.js), which a layout column never did.
  piButton(t, pane, terminal, open) {
    return div()
      .id(`ph-pi-${pane}`)
      .p(3)
      .rounded(4)
      .text_color(open ? t.accent : t.dim)
      .hover((s) => s.bg(t.hover).text_color(t.foreground))
      .on_click((_e, cx) => {
        cx.stop_propagation();
        if (open) run("pane.close", { pane: open.pane });
        else if (terminal)
          run("pane.split", {
            direction: "right",
            pane,
            mod: PANEL.mod,
            props: { terminal },
          });
      })
      .child(svg("mods/herdr-van/icons/file-diff.svg").size(14));
  }

  render(_cx) {
    const t = theme();
    const p = this.me();
    if (!p) return div();
    const openPanel = isPi(p) ? this.panel(p.tab) : null;
    const modPane = p.mod === PANEL.mod;
    // Whose changes the panel shows: it publishes that per tab (mods/herdr-filechanges),
    // because a mod pane carries no props a header could read. Muted, next to the name.
    const watched = modPane ? shared(CHANGES.state)?.[p.tab] ?? null : null;
    const name = modPane
      ? PANEL.label
      : p.name
        || ((p.program?.agent || p.program?.shell) && p.program.name) || p.title || p.program?.name || "shell";
    const pic = modPane ? icon({ icon: PANEL.icon, tint: true }, 14, t.dim) : icon(p.program, 14, t.dim);
    const st = p.status;
    const pane = p.pane;
    const bottom = paneFrame(layout())?.header?.position === "bottom";
    return h_flex()
      .id(`pane-head-${pane}`)
      .size_full()
      .px(10)
      .gap(8)
      .items_center()
      .bg(t.background)
      .when(bottom, el => el.border_t(1))
      .when(!bottom, el => el.border_b(1))
      .border_color(t.border)
      .text_size(12)
      .on_hover((hovered, cx) => {
        this.hovered = hovered;
        cx.notify();
      })
      .on_click(() => run("pane.focus", { pane }))
      .when(Boolean(pic), (el) => el.child(pic))
      .child(div().flex_none().truncate().max_w(260).font_medium().text_color(t.foreground).child(name))
      .when(Boolean(watched), (el) => el.child(div().flex_none().text_size(10.5).text_color(t.dim)
        .child(watched.sources > 1 ? `${watched.address} +${watched.sources - 1}` : watched.address)))
      .child(div().flex_1().truncate().text_color(t.dim).child(folder(p.cwd)))
      .when(st === "working", (el) => el.child(svg("mods/herdr-van/icons/spinner.svg").size(12).flex_none().text_color(t.working).spin(900)))
      .when(st === "blocked", (el) => el.child(div().flex_none().px(6).h(18).flex().items_center().rounded(5).bg(t.blocked + "26").text_size(10.5).font_semibold().text_color(t.blocked).child("Needs you")))
      .when(st === "done", (el) => el.child(div().size(7).flex_none().rounded(4).bg(t.done)))
      .when(this.hovered, (el) =>
        el.when(isPi(p), (e) => e.child(this.piButton(t, pane, p.terminal, openPanel)))
          .child(this.button(t, `ph-r-${pane}`, "split-right", "pane.split", { direction: "right", pane }))
          .child(this.button(t, `ph-d-${pane}`, "split-down", "pane.split", { direction: "down", pane }))
          .child(this.button(t, `ph-z-${pane}`, p.zoomed ? "unzoom" : "zoom", "pane.zoom", { pane }))
          .child(this.button(t, `ph-x-${pane}`, "close", "pane.close", { pane })));
  }
}
