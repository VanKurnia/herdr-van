// Jump: the prefix's go-to popup. Every space and its tabs in document order,
// then the workspaces saved from closed spaces, in one list you filter by
// typing. A space row goes to the space's active tab, a tab row to that tab, a
// saved row restores that workspace.
//
// Read with props() so the layout router can hand it { part: "jump" }.

import { View, div } from "gpui-kit";
import { v_flex, h_flex, InputState, Input, ScrollHandle } from "gpui-base";
import { closeOverlay, panes, props, run, spaces, theme } from "herdr";
import { avatar, folderName, framed, nameLine, sectionTitle, spaceAvatar, spaceIcons, treeLines } from "./lib.js";
import { list, openWorkspace } from "./workspace.js";

const LIST_MAX = 560;
// The rows the sidebar draws: its section titles, the cards its spaces wear, and the 22 px a
// hanging tab takes. Kept together so the popup's height follows what it holds.
const HEAD_H = 31;
const CARD_H = 54; // a card's 50 px and its 4 px gap
const TAB_H = 22;

export default class Jump extends View {
  init(_props, cx) {
    this.filter = "";
    this.at = null;
    this.rows = [];
    this.scroll = ScrollHandle.new();
    this.scrolled = null; // the `at` last revealed, so one request per move
    this.input = InputState.new({ placeholder: "Go to a space, a tab or a saved workspace…" });
    this.input.on("change", (_e, cx) => {
      this.filter = this.input.value();
      // The list narrowed under the selection: start again from the top.
      this.at = 0;
      cx.notify();
    });
    this.input.on("submit", (_e, cx) => this.go(this.selected(), cx));
    this.input.focus();
    // A popup lays out after its view is built, which can take the keyboard
    // back from the input; ask for it again once the list is on screen.
    cx.timer.after(600, () => this.input.focus());
    this.handle = cx.focus_handle();
  }

  // A mod pane has no overlay to close.
  close() {
    if (props().overlay) closeOverlay(props().overlay);
  }

  // Every space and its tabs, then the workspaces no live space answers for.
  // The filter reads the names you gave things, never what a tab happens to
  // run: naming a space brings all of its tabs, naming a tab brings that row
  // alone, with its space in front.
  items() {
    const f = this.filter.trim().toLowerCase();
    const has = (text) => !f || text.toLowerCase().includes(f);
    const sp = spaces();
    const ps = panes();
    const rows = [];
    for (const s of sp) {
      const own = has(s.name);
      const tabs = s.tabs.map((tab) => ({
        kind: "tab",
        s,
        tab,
        who: [...new Set(ps.filter((p) => p.tab === tab.id).map((p) => p.mod ?? p.program?.name ?? "shell"))].join(" · "),
      }));
      const shown = own ? tabs : tabs.filter((r) => has(r.tab.name)).map((r) => ({ ...r, ctx: s.name }));
      if (!own && !shown.length) continue;
      if (own) rows.push({ kind: "space", s });
      // The tree's corner hovers over the last of them, as a card's runners do.
      shown.forEach((r, n) => { r.last = n === shown.length - 1; });
      rows.push(...shown);
    }
    const live = new Set(sp.map((s) => s.id));
    const saved = list().records.filter((r) => (!r.live || !live.has(r.live)) && has(r.name));
    // The sidebar's two titles, the same in the popup: a group with nothing to show gets none.
    if (rows.length) rows.unshift({ kind: "head", label: "Spaces" });
    if (saved.length) rows.push({ kind: "head", label: "Saved" }, ...saved.map((rec) => ({ kind: "saved", rec })));
    return rows;
  }

  pickable() {
    return this.rows.filter((r) => r.kind !== "head");
  }

  selected() {
    return this.pickable()[this.at ?? 0];
  }

  key(e, cx) {
    if (e.key === "escape") {
      cx.stop_propagation();
      this.close();
      return;
    }
    const step = e.key === "down" ? 1 : e.key === "up" ? -1 : 0;
    const count = this.pickable().length;
    if (!step || !count) return;
    this.at = (((this.at ?? 0) + step) % count + count) % count;
    cx.stop_propagation();
    cx.notify();
  }

  go(row, cx) {
    if (!row) return;
    this.close();
    if (row.kind === "tab") run("tab.select", { id: row.tab.id });
    else if (row.kind === "space") {
      run("space.select", { id: row.s.id });
      const active = row.s.tabs.find((t) => t.active);
      if (active) run("tab.select", { id: active.id });
    } else if (row.kind === "saved") openWorkspace(row.rec, cx);
  }

  render() {
    const t = theme();
    // One pass: the icon each live space wears, or else the letter tile.
    const icons = spaceIcons();
    const rows = (this.rows = this.items());
    const pickable = rows.filter((r) => r.kind !== "head");
    // Opens on the tab you are already in.
    if (this.at === null) this.at = Math.max(0, pickable.findIndex((r) => r.kind === "tab" && r.s.active && r.tab.active));
    this.at = Math.min(this.at, Math.max(0, pickable.length - 1));
    const sel = pickable[this.at];
    // ↑↓ move `at` whether or not that row is on screen. This request is made during render,
    // so no notify is needed: it is consumed after layout.
    if (this.at !== this.scrolled) {
      this.scrolled = this.at;
      const index = rows.indexOf(sel);
      if (index >= 0) this.scroll.scroll_to_item(index);
    }
    const rowHeight = (r) => (r.kind === "head" ? HEAD_H : r.kind === "tab" ? TAB_H : CARD_H);
    const height = Math.min(LIST_MAX, rows.reduce((n, r) => n + rowHeight(r), 0));

    const rowId = (r) => (r.kind === "head"
      ? `head-${r.label}`
      : `${r.kind}-${r.kind === "space" ? r.s.id : r.kind === "tab" ? r.tab.id : r.rec.id}`);
    // Only a row with a status gets a dot.
    const dot = (status) => div().w(12).flex_none().text_color(t[status] ?? t.dim).child(status ? "●" : "·");

    // A group's title, exactly the sidebar's: the mark, the name in small caps, the hairline
    // rule taking the rest of the width, then how many the group holds.
    const head = (r) => {
      const count = rows.filter((x) => x.kind === (r.label === "Spaces" ? "space" : "saved")).length;
      const icon = r.label === "Spaces" ? "mods/herdr-van/icons/monitor.svg" : "mods/herdr-van/icons/floppy.svg";
      return h_flex()
        .id(`jump-${rowId(r)}`)
        .h(HEAD_H)
        .flex_none()
        .px(2)
        .pt(8)
        .items_center()
        .text_color(t.accent)
        .child(sectionTitle(t, { label: r.label, tone: t.accent, icon, right: div().text_color(t.dim).child(String(count)) }));
    };

    // A space, or a stored workspace, as the sidebar's card: its tile in a frame, its name, and
    // the one line of true things the row has to say. The selected row wears the border an
    // active space's card wears, and a stored one is dimmed the way the sidebar dims it.
    const card = (r, art, name, sub, tail, dim) => h_flex()
      .id(`jump-${rowId(r)}`)
      .flex_none()
      .mb(4)
      .p(5)
      .gap(8)
      .items_center()
      .border(1)
      .border_color(r === sel ? t.accent : t.border)
      .bg(t.chrome + "99")
      .when(dim, (el) => el.opacity(0.55))
      .cursor_pointer()
      .hover((s) => s.bg(t.hover))
      .on_click((_e, cx) => this.go(r, cx))
      .child(framed(t, art))
      .child(v_flex().flex_1().min_w(0).gap(1).justify_center()
        .child(nameLine(t, name, dim ? t.muted : t.foreground, false, null))
        .child(div().min_w(0).truncate().text_size(11).text_color(t.dim).child(sub)))
      .when(Boolean(tail), (el) => el.child(tail));

    const row = (r) => {
      if (r.kind === "head") return head(r);
      if (r.kind === "space") {
        return card(r, spaceAvatar(t, r.s, icons, 32), r.s.name, r.s.folder ?? "", dot(r.s.status), false);
      }
      if (r.kind === "saved") {
        // A record saved from an unnamed space carries no name of its own; its folder stands in.
        const name = r.rec.name || folderName(r.rec.folder);
        const tabs = `${r.rec.tabs.length} tab${r.rec.tabs.length === 1 ? "" : "s"} · closed`;
        return card(r, avatar(t.dim, name, t.chrome, r.rec.icon, 32), name, tabs,
          div().text_size(11).text_color(t.accent).child("open"), true);
      }
      // A tab hangs under its space's card the way a runner does: a hairline elbow, then it.
      const here = r.s.active && r.tab.active;
      return h_flex()
        .id(`jump-${rowId(r)}`)
        .h(TAB_H)
        .flex_none()
        .pl(9)
        .pr(7)
        .items_center()
        .text_size(11.5)
        .rounded_r(7)
        .when(r === sel, (el) => el.bg(t.selected))
        .hover((s) => s.bg(t.hover))
        .cursor_pointer()
        .on_click((_e, cx) => this.go(r, cx))
        .child(treeLines(t, [r.last ? "└" : "├"], TAB_H).mr(5))
        .when(!!r.ctx, (el) => el.child(div().flex_none().text_size(11).text_color(t.dim).child(`${r.ctx} ·`)))
        .child(div().flex_none().max_w(200).truncate().text_color(here ? t.foreground : t.muted)
          .when(here, (d) => d.font_semibold()).child(r.tab.name))
        .child(div().flex_1().truncate().pl(8).text_size(11).text_color(t.dim).child(r.who || "empty"))
        .child(dot(r.tab.status));
    };

    return v_flex().id("jump").track_focus(this.handle).on_key_down((e, cx) => this.key(e, cx))
      .w_full().min_h(0).p(18).gap(10).bg(t.popover).text_size(13).text_color(t.foreground)
      .rounded(14).overflow_hidden().border_1().border_color(t.border)
      .child(h_flex().items_center().gap(10)
        .child(div().flex_1().text_size(15).font_semibold().text_color(t.foreground).child("Jump to…"))
        .child(div().pr(10).text_size(11).text_color(t.dim).child("Esc")))
      .child(h_flex().h(36).flex_none().px(10).gap(8).items_center().rounded(9).border_1().border_color(t.accent).bg(t.background)
        .child(Input.new(this.input).flex_1().h_full().text_size(12.8).text_color(t.foreground)))
      .when(rows.length > 0, (el) => el.child(
        div().id("jump-list").h(height).flex_none().min_h(0).overflow_y_scrollbar().track_scroll(this.scroll).children(rows.map((r) => row(r)))))
      .when(rows.length === 0, (el) => el.child(div().py(20).text_size(12).text_color(t.dim).child("Nothing matches")))
      .child(h_flex().gap(14).items_center().text_size(11).text_color(t.dim)
        .child(div().child("↑↓ move · Enter go · Esc close"))
        .child(div().text_color(t.muted).child(`${pickable.length} rows`)));
  }
}
