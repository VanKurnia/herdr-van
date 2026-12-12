import { div, svg } from "gpui-kit";
import { h_flex, v_flex } from "gpui-base";
import { theme, run, props, window, updates, exec, readTextFile, watchFolder, appHome, shared, checking } from "herdr";
import { findBlock, narrow, toggleSidebar } from "./lib.js";
import { MEDIA, GIF, OVERLAYS, armed } from "./links.js";

// The GIF windows are owned by their own launcher block (the invisible `gif` entry in this
// layout's `floating` array), because a window cannot hold the button that opens it — the mod
// does not exist while the windows are closed. This button only asks for the chooser, which is
// the same dialog the palette opens: pick one clip or ten, and the launcher opens a window for
// each. "Hide all" lives in the chooser, next to the list it belongs to.
function openGifChooser() {
  run("mod.open", { name: GIF.chooser });
}

// The footer's transport slot: three 26 px buttons wide, and the same width when it shows the clock, so
// swapping between the two faces moves nothing else in the row.
const TRANSPORT_W = 78;

// The brand's underline: the six swatches fastfetch prints along its bottom edge, in the theme's own
// colours (black and white are left out — they vanish on both appearances). Drawn as the three-lights
// dots a window corner wears, they sit in 6 px of a 46 px row, so they add no height and move nothing
// under them. The 2 px inset is the font's left side bearing: the row starts at the first glyph's ink,
// not at the text box's edge.
const ANSI_SWATCHES = ["ansi1", "ansi2", "ansi3", "ansi4", "ansi5", "ansi6"];
const ansiUnderline = (t) => h_flex().id("brand-ansi").h(6).ml(2).gap(8).items_center()
  .children(ANSI_SWATCHES.map((c, i) => div().id(`brand-ansi-${i}`).size(6).flex_none().rounded_full().bg(t[c] ?? t.dim)));

// The brand's text line: one height for the name, and the amount the name line and its dots hang below
// the row's centre so that the name's centre meets the logo's.
const BRAND_LINE = 20;
const BRAND_DROP = 9;

// 1:23, or 1:02:03 past the hour: the footer has room for the elapsed time only.
const clock = (seconds) => {
  const at = Math.max(0, Math.round(seconds || 0));
  const hours = Math.floor(at / 3600);
  const minutes = Math.floor((at % 3600) / 60);
  const rest = String(at % 60).padStart(2, "0");
  return hours ? `${hours}:${String(minutes).padStart(2, "0")}:${rest}` : `${minutes}:${rest}`;
};

// ── Brand config ─────────────────────────────────────────────
// The name lives in mods-config/herdr-van.json ({"brand": {"name": "..."}}).
// The older home-root herdr-van-config.json is still read, so a copy made
// before the move keeps working. Empty = this computer's username (else
// "Herdr"); any string pins it. Hovering the brand always reveals "Herdr".
// Edits apply live.

export default class Chrome {
  init(_props, cx) {
    // Whether the pointer is on the transport slot. The footer shows the elapsed time there while the
    // pointer is away and the prev / play-pause / next buttons while it is on it: one slot, two faces,
    // so the buttons cost no width when they are not wanted.
    this.transportHover = false;
    // Whether the pointer is on the brand's own row. Its buttons are drawn only then, so the top-left
    // corner stays a logo and a name until the person reaches for it, and the sidebar below never
    // makes them appear.
    this.blockHover = false;
    if (props()?.part === "footer") return;
    // The brand is the only part that shows the name, so `whoami`, the config watcher
    // and the symlink probe belong to that part alone.
    this.brandUser = null; // null = resolving (shows fallback), or unresolvable
    this.brandFixed = "";
    // A check loads and draws the mod; it must not run `whoami` or ask powershell about a symlink.
    if (checking()) return;
    cx.spawn(async (cx) => {
      try {
        const r = await exec("whoami");
        const raw = (r.stdout || "").trim().split(/[\\/]/).pop();
        if (raw) this.brandUser = raw;
      } catch { /* keep fallback */ }
      cx.notify();
    });
    const home = appHome();
    const configs = `${home}/mods-config`;
    // Our own configs live in mods-config/ (the rule is in AGENTS.local.md). The
    // home-root file is still read, second: the move is one file, and a copy from
    // before it must not lose the person's name.
    const candidates = [`${configs}/herdr-van.json`, `${home}/herdr-van-config.json`];
    const isConfig = (path) => /(^|[\\/])(herdr-van\.json|herdr-van-config\.json)$/.test(path);
    const load = async (cx) => {
      let fixed = "";
      for (const path of candidates) {
        try {
          const text = await readTextFile(path);
          const cfg = text ? JSON.parse(text) : null;
          fixed = typeof cfg?.brand?.name === "string" ? cfg.brand.name : "";
          break;
        } catch { /* try the next candidate */ }
      }
      this.brandFixed = fixed;
      cx.notify();
    };
    // The config may be a symlink into a repo: watch the real folder too,
    // so edits from either side reload. Both loops filter by filename.
    const watchLoop = async (dir, cx) => {
      await load(cx);
      try {
        for (;;) {
          const changed = await watchFolder(dir);
          if (changed.some(isConfig)) await load(cx);
        }
      } catch { /* watcher ends with the copy */ }
    };
    // The home watch is recursive on Windows and macOS, so it already covers
    // mods-config/; watching that folder as well keeps the config live on the
    // platforms where it is not.
    cx.spawn(async (cx) => { await watchLoop(home, cx); });
    cx.spawn(async (cx) => { await watchLoop(configs, cx); });
    // A symlinked config points somewhere else, and an edit there changes that
    // folder, not this one. fs/promises can read files but cannot resolve a link
    // (no lstat/readlink), so only Windows — through powershell — can be asked,
    // and only when there is a config to ask about.
    cx.spawn(async (cx) => {
      const platform = window()?.platform;
      if (platform && platform !== "windows") return;
      try {
        let file = null;
        for (const path of candidates) {
          try { await readTextFile(path); file = path; break; } catch { /* next */ }
        }
        if (!file) return;
        const r = await exec("powershell", ["-NoProfile", "-Command", `(Get-Item ${JSON.stringify(file)}).Target`]);
        const target = (r.stdout || "").trim();
        if (target) {
          const dir = target.split(/[\\/]/).slice(0, -1).join("/");
          if (dir && dir !== home) await watchLoop(dir, cx);
        }
      } catch { /* not a link, or no powershell: home loop covers it */ }
    });
  }
  brandName() {
    return this.brandFixed || this.brandUser || "Herdr";
  }
  button(id, label, action, tip) {
    const t = theme();
    return div().id(id).size(26).flex_none().flex().items_center().justify_center().rounded(6).text_color(t.muted).hover(s => s.bg(t.hover).text_color(t.foreground))
      .when(Boolean(tip), el => el.tooltip(tip))
      .on_mouse_down("left", (_e, cx) => cx.stop_propagation()).on_click(action).child(label);
  }
  render() {
    const t = theme();
    const collapsed = narrow();
    if (props()?.part === "footer") {
      // The prefix mod publishes its waiting state; the badge is that state and
      // nothing else, so an idle footer says nothing about the prefix.
      const prefixArmed = armed();
      // The now-playing toggle, the gear, and the prefix badge: an accent chip
      // reading `⌥ Prefix`, right end.
      // On the rail it would crowd the gear, so the agents list's strip carries the
      // glyph alone instead (agents.js) and this row stays one gear; the
      // now-playing toggle is left out there for the same reason.
      const media = findBlock(MEDIA.block);
      const mediaOn = Boolean(media) && !media.hidden;
      // The media mod publishes what its transport draws: this footer cannot read its payload.
      const now = shared(MEDIA.state);
      const playing = mediaOn && now?.session && !now.stale;
      const transport = playing
        ? h_flex().id("media-transport").w(TRANSPORT_W).h(26).flex_none().items_center().justify_end().gap(0)
          // The whole slot is the hover target, clock included: moving onto the time is what reveals the
          // buttons, and leaving it is what brings the time back.
          .on_hover((on, cx) => {
            if (on === this.transportHover) return;
            this.transportHover = on;
            cx.notify();
          })
          .when(!this.transportHover, el => el.child(div().text_size(10).text_color(t.muted).child(clock(now.pos))))
          .when(this.transportHover, el => el
            .child(this.button("media-prev", svg(MEDIA.icon("prev")).size(11), () => run(MEDIA.commands.prev)))
            .child(this.button("media-toggle", svg(MEDIA.icon(now.playing ? "pause" : "play")).size(11), () => run(MEDIA.commands.toggle)))
            .child(this.button("media-next", svg(MEDIA.icon("next")).size(11), () => run(MEDIA.commands.next))))
        : null;
      const nowPlaying = h_flex().id("media-toggle").size(28).flex_none().flex().items_center().justify_center().rounded(8)
        .text_color(mediaOn ? t.accent : t.muted).cursor_pointer()
        .tooltip(mediaOn ? "Turn the now-playing row off" : "Turn the now-playing row on")
        .hover(s => s.bg(t.hover).text_color(t.foreground))
        .on_click(() => run("layout.toggle", { id: "media" }))
        .child(svg(MEDIA.rowIcon).size(14));
      const floating = shared(GIF.state) === true; // absent means nothing chosen yet
      const gifButton = h_flex().id("gif-toggle").size(28).flex_none().flex().items_center().justify_center().rounded(8)
        .text_color(floating ? t.accent : t.muted).cursor_pointer()
        .tooltip(floating ? "Choose which GIFs float" : "Float GIFs from custom-gif")
        .hover(s => s.bg(t.hover).text_color(t.foreground))
        .on_click(() => openGifChooser())
        .child(svg(GIF.icon).size(14));
      const gear = h_flex().id("settings").size(28).flex_none().flex().items_center().justify_center().gap(4).rounded(8)        .text_color(t.muted)
        .hover(s => s.bg(t.hover).text_color(t.foreground)).cursor_pointer()
        .on_click(() => run("app.settings")).child(svg(`mods/herdr-van/icons/settings.svg`).size(14))
        .when(Boolean(updates().app.ready), el => el.child(div().size(6).rounded_full().bg(t.accent)));
      const badge = div().px(7).h(18).gap(3).rounded(5)
        .flex_none().flex().items_center().justify_center()
        .text_size(10.5).font_semibold()
        .bg(t.accent).text_color(t.accent_foreground)
        .child(svg(`mods/herdr-van/icons/option.svg`).size(11).flex_none())
        .child("Prefix");
      return v_flex().id("sidebar-footer").size_full().border_t(1).border_color(t.border).px(8).justify_center()
        .child(h_flex().w_full().items_center().gap(2)
          .when(!collapsed, el => el.child(nowPlaying))
          .when(!collapsed, el => el.child(gifButton))
          .child(gear)
          .child(div().flex_1())
          // One slot at the right end, and its contents hug that end: the clock's right edge and the last
      // button's right edge are the same pixel, so the time does not float in the middle of the space
      // the buttons need. The three buttons fill the slot exactly (3 x 26 px).
          .when(prefixArmed && !collapsed, el => el.child(badge))
          .when(Boolean(transport) && !prefixArmed && !collapsed, el => el.child(transport)));
    }
    // The brand's buttons are drawn only while the pointer is on the brand's own row: the search and
    // the sidebar toggle belong to this corner, not to the whole sidebar.
    const pointed = this.blockHover === true;
    const macos = window()?.platform === "macos";
    // The spaces section, shown or folded away. `hidden` is the layout block's own state, so a fold
    // survives a restart and the agents section takes the height it frees.
    const spacesShown = findBlock("spaces")?.hidden !== true;
    // The rail has room for one mark: the logo, which becomes the sidebar's toggle
    // while the pointer is on the brand. On macOS the traffic lights fill that row.
    const railLogo = collapsed && !macos && !pointed;
    return h_flex().id("sidebar-brand").size_full().pl(collapsed ? 0 : 14).pr(collapsed ? 0 : 10).gap(4).items_center().text_size(13.5)
      .on_hover((on, cx) => {
        if (on === this.blockHover) return;
        this.blockHover = on;
        cx.notify();
      })
      .when(collapsed, el => el.justify_center())
      .when(macos && !collapsed, el => el.pl(76))
      .when(!collapsed, el => el.child(h_flex().flex_1().gap(8).items_center()
        .on_hover((h, cx) => { this.brandHover = h; cx.notify(); })
        .child(svg(`mods/herdr-van/icons/terminal.svg`).size(20).text_color(t.accent))
        // The name line and its dots hang lower than the row's centre, so the name's centre meets the
        // logo's centre instead of the logo being lifted to meet the text.
        .child(v_flex().flex_none().gap(3).min_w(0).mt(BRAND_DROP)
          .child(div().h(BRAND_LINE).flex().items_center()
            .child(div().font_semibold().text_color(t.foreground).truncate().child(this.brandHover ? "Herdr" : this.brandName())))
          .child(ansiUnderline(t)))))
      .when(railLogo, el => el.child(svg(`mods/herdr-van/icons/terminal.svg`).size(20).text_color(t.accent)))
      .when(pointed && !collapsed, el => el.child(this.button("search", svg("mods/herdr-van/icons/search.svg").size(15), () => run("mod.open", { name: OVERLAYS.picker }))))
      .when(pointed && !collapsed, el => el.child(this.button("spaces-toggle", svg("mods/herdr-van/icons/monitor.svg").size(15),
        () => run("layout.toggle", { id: "spaces" }),
        spacesShown ? "Hide the spaces section" : "Show the spaces section")))
      // On the macOS rail the traffic lights fill the row, so the `b` key unfolds it there.
      .when(pointed && !(collapsed && macos), el => el.child(this.button("sidebar-toggle", svg("mods/herdr-van/icons/sidebar.svg").size(15), toggleSidebar)));
  }
}
