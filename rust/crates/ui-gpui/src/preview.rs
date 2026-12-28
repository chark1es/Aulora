//! Read-only sample material. The inbox opens normal workspace destinations.
use super::*;

const INBOX_ITEMS: [(&str, &str, Tab); 4] = [
    (
        "Theo Park",
        "Can you check the northern loop on your phone?",
        THEO,
    ),
    ("Mira Solen", "Which cover do you prefer?", Tab(15)),
    (
        "#general",
        "Nina shared the packing list for the field trip.",
        GENERAL,
    ),
    (
        "Review requested",
        "Cache the northern loop for offline use",
        GITHUB,
    ),
];

pub(super) const REVIEWS: [(&str, &str, &str); 2] = [
    (
        "offline-tiles #42 · Theo Park",
        "Cache the northern loop for offline use",
        "Keep the last complete map pack until the new download finishes. Check that the loop still opens in airplane mode after an interrupted update.",
    ),
    (
        "field-guide #18 · Mira Solen",
        "Use the cover palette on the trail map",
        "The lake now uses the blue from the cover. Check the contrast where the northern trail crosses the contour lines at phone size.",
    ),
];

impl Shell {
    pub(super) fn preview(&self, tab: Tab, cx: &Context<Self>) -> Div {
        let colors = self.colors();
        let route = self.views.routes[&tab];
        let content = match route {
            GUIDE => col()
                .gap_4()
                .child(art("valley").w_full().h(s(46)).rounded(s(2)))
                .child(heading("The northern loop"))
                .child("From the north trailhead, follow the ridge to the lake overlook. The switchbacks below the lake lead down to the river and the first campsite.")
                .child(bold("Map check"))
                .child("Open the July map pack before leaving the trailhead. Compare the bends above the lake with the paper map and mark any missing turns.")
                .child(bold("At the river"))
                .child("Compare route recordings at camp. Bring the marked maps to the Sunday debrief."),
            INBOX => col().gap_1().children(INBOX_ITEMS.into_iter().enumerate().map(|(i,(source,text,target))| {
                control(colors, ["theo-dm","mira-dm","packing","tiles"][i], format!("{source}. {text}"))
                    .stable(format!("inbox.{}.{i}", tab.0))
                    .justify_start().p_3().hover(|x| x.bg(c(colors.surface_2)))
                    .child(col().min_w_0().gap_1().child(bold(source)).child(div().text_color(c(colors.rail_text)).child(text)))
                    .on_click(cx.listener(move |this, e: &ClickEvent, w, cx| {
                        this.visit(target, false, commands::primary(e.modifiers()), e.modifiers().shift, w, cx);
                    }))
            })),
            GITHUB => col().gap_2()
                .child(tiny("Sample review requests").text_color(c(colors.text_muted)))
                .children(REVIEWS.into_iter().enumerate().map(|(i,(source,title,detail))| {
                    let open = self.views.reviews.get(&tab) == Some(&i);
                    col().flex_none()
                        .child(control(colors, ["tiles","guide"][i],format!("{source}. {title}"))
                            .stable(format!("review.{}.{i}", tab.0))
                            .aria_expanded(open)
                            .justify_start().gap_3().p_3().bg(c(colors.surface_2)).hover(|x| x.bg(c(colors.surface_3)))
                            .child(col().flex_1().min_w_0().gap_1()
                                .child(div().text_color(c(colors.text_muted)).child(source))
                                .child(div().font_weight(weight(Weight::Semibold)).child(title)))
                            .child(icon(colors, if open {"down"} else {"right"}))
                            .on_click(cx.listener(move |this,_,_,cx| {
                                if open { this.views.reviews.remove(&tab); }
                                else { this.views.reviews.insert(tab,i); }
                                cx.notify();
                            })))
                        .when(open,|x| x.child(div().p_3().child(detail)))
                })),
            _ => unreachable!(),
        };
        col().flex_1().min_h_0().p_3().child(
            col()
                .id(("preview", tab.0 as usize))
                .stable(format!("preview.{}", tab.0))
                .track_focus(&self.views.previews[&tab])
                .role(Role::Article)
                .aria_label(navigation::title(route))
                .focus(|x| x.shadow(ring(colors)))
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .p_3()
                .items_center()
                .child(content.w_full().max_w(s(160)).flex_none()),
        )
    }
}
