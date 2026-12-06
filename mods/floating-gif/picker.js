import { div, image } from "gpui-kit";
import { h_flex, v_flex } from "gpui-base";
import { DIR } from "./store.js";

function row(host, t, name) {
  const ticked = host.chosen.has(name);
  return h_flex()
    .id(`pick-${name}`)
    .flex_none().gap(10).items_center().px(10).py(6).rounded(6)
    .when(host.chooserHover === name, (el) => el.bg(t.hover))
    .when(ticked, (el) => el.bg(t.selected))
    .on_hover((hovered, cx) => {
      const next = hovered ? name : null;
      if (next !== host.chooserHover) { host.chooserHover = next; cx.notify(); }
    })
    .on_click((_event, cx) => { host.toggleChoice(name); cx.notify(); })
    .child(
      div().flex_none().size(14).rounded(4)
        .border(1).border_color(ticked ? t.accent : t.input)
        .when(ticked, (el) => el.bg(t.accent))
        .when(ticked, (el) =>
          el.child(div().size_full().items_center().justify_center()
            .child(div().w(6).h(6).rounded(2).bg(t.accent_foreground)))),
    )
    .child(
      div().flex_none().w(48).h(48).rounded(4).bg(t.canvas).items_center().justify_center()
        .child(image(`${DIR}/${name}`).h(44)),
    )
    .child(div().flex_1().min_w(0).truncate().text_size(13).text_color(t.foreground).child(name));
}

export function chooser(host, t) {
  const count = host.chosen.size;
  return v_flex()
    .id("chooser")
    .gap(10).p(14).size_full()
    .child(
      v_flex().flex_none().gap(2)
        .child(div().text_size(14).font_semibold().text_color(t.foreground).child("Floating GIFs"))
        .child(
          div().text_size(11).text_color(t.muted)
            .child(host.chooserNames.length
              ? `${host.chooserNames.length} in ${DIR}/ — pick one or more`
              : `drop a .gif into ${DIR}/`),
        ),
    )
    .child(
      v_flex().flex_1().min_h(0).gap(2).overflow_y_scrollbar()
        .when(host.chooserError, (el) => el.child(div().text_size(12).text_color(t.blocked).child(host.chooserError)))
        .children(host.chooserNames.map((name) => row(host, t, name))),
    )
    .child(
      h_flex().flex_none().gap(8).items_center()
        .child(
          div().flex_1().text_size(11).text_color(count ? t.muted : t.working)
            .child(count ? `${count} selected` : "pick at least one"),
        )
        .child(
          h_flex().id("chooser-hide").gap(6).items_center().px(10).py(5).rounded(6)
            .bg(t.raised).text_color(t.muted).cursor_pointer()
            .hover((s) => s.bg(t.hover).text_color(t.foreground))
            .on_click((_event, cx) => host.hideAll(cx))
            .child(div().text_size(12).child("Hide all")),
        )
        .child(
          h_flex().id("chooser-show").gap(6).items_center().px(12).py(5).rounded(6)
            .bg(count && host.loaded ? t.solid : t.raised)
            .text_color(count && host.loaded ? t.solid_foreground : t.dim)
            .when(count && host.loaded, (el) => el.cursor_pointer())
            .when(count && host.loaded, (el) => el.hover((s) => s.opacity(0.9)))
            .on_click((_event, cx) => host.confirmChoice(cx))
            .child(div().text_size(12).font_medium().child(count ? `Show ${count}` : "Show")),
        ),
    );
}
