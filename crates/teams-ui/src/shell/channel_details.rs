//! A channel's details, as Teams' header button "Open channel details" shows them at the right of the channel: its
//! people with See all, its description with Edit description, and its options (Find in channel, Manage channel,
//! Manage notifications), each only where the account may use it.

use super::*;
use crate::channel_menu::{self, ChannelChoice};
use crate::manage_team::ManageTab;
use gpui_component::Selectable as _;

/// The pane's width, px, as Find in chat's.
const WIDTH: f32 = crate::chat_find::WIDTH;

impl Shell {
    /// The header's "Open channel details" button, selected while they are open.
    pub(super) fn channel_details_button(&self, id: &str, cx: &mut Context<Self>) -> AnyElement {
        let open = self.channel_details.as_deref() == Some(id);
        let id = id.to_owned();
        crate::icons::selected_by(
            "channel-header-details",
            crate::icons::icon_button("channel-header-details", Glyph::INFO, "Open channel details")
                .selected(open)
                .on_click(cx.listener(move |this, _: &gpui::ClickEvent, _, cx| this.toggle_channel_details(&id, cx))),
        )
        .into_any_element()
    }

    /// Opens channel `id`'s details (Find in channel closes), or closes them.
    pub fn toggle_channel_details(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.channel_details.as_deref() == Some(id) {
            self.channel_details = None;
        } else {
            if let Some((find, _)) = self.finds.get(id) {
                find.clone().update(cx, crate::chat_find::ChatFind::close);
            }
            self.channel_details = Some(id.to_owned());
        }
        cx.notify();
    }

    /// Whether channel `id`'s details are open.
    #[must_use]
    pub fn channel_details_open(&self, id: &str) -> bool {
        self.channel_details.as_deref() == Some(id)
    }

    pub(super) fn channel_details_pane(&self, id: &str, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.channel_details.as_deref() != Some(id) {
            return None;
        }
        let (team, channel) = self.channel_team(id, cx)?;
        let palette = theme::current(cx);
        let offered: Vec<&'static str> = channel_menu::sections(&team, &channel, self.core.read_only())
            .into_iter()
            .flatten()
            .map(|choice| choice.key())
            .collect();
        let close = crate::icons::selected_by(
            "channel-details-close",
            crate::icons::icon_button("channel-details-close", Glyph::X, "Close")
                .small()
                .on_click(cx.listener(|this, _: &gpui::ClickEvent, _, cx| {
                    this.channel_details = None;
                    cx.notify();
                })),
        );
        let header = div()
            .h(px(48.0))
            .flex_none()
            .pl_4()
            .pr_2()
            .flex()
            .items_center()
            .child(
                div()
                    .flex_1()
                    .text_size(px(14.0))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(tr("In this channel")),
            )
            .child(close);
        let sections = [
            Some(Self::details_people(&team, palette, cx)),
            Some(Self::details_description(
                &team,
                &channel,
                offered.contains(&"edit"),
                palette,
                cx,
            )),
            Some(Self::details_options(&team, &channel, &offered, palette, cx)),
        ];
        Some(
            div()
                .debug_selector(|| "channel-details".to_owned())
                .id("channel-details")
                .w(px(WIDTH))
                .h_full()
                .flex_none()
                .flex()
                .flex_col()
                .border_l_1()
                .border_color(rgb(palette.border))
                .bg(rgb(palette.surface))
                .overflow_y_scroll()
                .child(header)
                .children(sections.into_iter().flatten())
                .into_any_element(),
        )
    }

    fn details_people(team: &teams_store::Team, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        let team_id = team.id.clone();
        let see_all = details_link("channel-details-people-all", "See all", palette).on_click(cx.listener(
            move |this, _: &gpui::ClickEvent, window, cx| {
                this.open_manage_team(team_id.clone(), ManageTab::Members, window, cx);
            },
        ));
        details_section(
            "channel-details-people",
            trf("People ({0})", &[&team.about.people]),
            palette,
        )
        .child(div().flex().child(see_all))
        .into_any_element()
    }

    fn details_description(
        team: &teams_store::Team,
        channel: &teams_store::TeamChannel,
        editable: bool,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let text = if channel.about.description.is_empty() {
            tr("No description").to_owned()
        } else {
            channel.about.description.clone()
        };
        let edit = editable.then(|| {
            let (team, channel) = (team.clone(), channel.clone());
            details_link("channel-details-edit", "Edit description", palette).on_click(cx.listener(
                move |this, _: &gpui::ClickEvent, window, cx| {
                    this.channel_chosen(&team, &channel, ChannelChoice::Edit, window, cx);
                },
            ))
        });
        details_section("channel-details-description", tr("Description").to_owned(), palette)
            .child(
                div()
                    .debug_selector(|| "channel-details-description-text".to_owned())
                    .text_size(px(14.0))
                    .child(text),
            )
            .children(edit.map(|edit| div().flex().child(edit)))
            .into_any_element()
    }

    fn details_options(
        team: &teams_store::Team,
        channel: &teams_store::TeamChannel,
        offered: &[&'static str],
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let find = details_option("channel-details-find", (Glyph::SEARCH, "Find in channel"), palette)
            .on_click(cx.listener(|this, _: &gpui::ClickEvent, window, cx| this.find_in_chat(window, cx)));
        let choices = [
            (ChannelChoice::Manage, Glyph::SETTINGS, "Manage channel"),
            (ChannelChoice::Notifications, Glyph::BELL, "Manage notifications"),
        ];
        let rows = choices
            .into_iter()
            .filter(|(choice, ..)| offered.contains(&choice.key()))
            .map(|(choice, glyph, label)| {
                let (team, channel) = (team.clone(), channel.clone());
                details_option(format!("channel-details-{}", choice.key()), (glyph, label), palette)
                    .on_click(cx.listener(move |this, _: &gpui::ClickEvent, window, cx| {
                        this.channel_chosen(&team, &channel, choice.clone(), window, cx);
                    }))
                    .into_any_element()
            });
        details_section("channel-details-options", tr("Options").to_owned(), palette)
            .child(find)
            .children(rows)
            .into_any_element()
    }
}

/// A section of the details: its heading over what it holds, a line under it.
fn details_section(selector: &'static str, heading: String, palette: Palette) -> gpui::Div {
    div()
        .debug_selector(move || selector.to_owned())
        .px_4()
        .py_3()
        .flex()
        .flex_col()
        .gap_2()
        .border_b_1()
        .border_color(rgb(palette.border))
        .child(
            div()
                .text_size(px(14.0))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .child(heading),
        )
}

/// A link of a section, in the brand colour.
fn details_link(selector: &'static str, label: &'static str, palette: Palette) -> gpui::Stateful<gpui::Div> {
    div()
        .debug_selector(move || selector.to_owned())
        .id(selector)
        .text_size(px(14.0))
        .text_color(rgb(palette.brand))
        .cursor_pointer()
        .hover(gpui::Styled::underline)
        .child(tr(label))
}

/// An option row: its icon and words.
fn details_option(
    selector: impl Into<String>,
    (glyph, label): (Glyph, &'static str),
    palette: Palette,
) -> gpui::Stateful<gpui::Div> {
    let selector = selector.into();
    div()
        .debug_selector({
            let selector = selector.clone();
            move || selector.clone()
        })
        .id(SharedString::from(selector))
        .h(px(36.0))
        .px_2()
        .flex()
        .items_center()
        .gap_3()
        .rounded_md()
        .text_size(px(14.0))
        .cursor_pointer()
        .hover(move |row| row.bg(rgb(palette.hover)))
        .child(glyph.icon().size(px(18.0)))
        .child(tr(label))
}
