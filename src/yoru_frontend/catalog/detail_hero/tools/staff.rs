use std::time::Duration;

use yoru::{NodeId, Ui, layout::StackLayout, raw_elements::frame::Frame, utils::Size};
use zanui::backend::community::{self, Staff};

use crate::yoru_frontend::{
    Context, action, action_button,
    catalog::{detail::links, replace, slot, styled_text_block, wrapped},
    failure,
    i18n::tr,
    label, markdown,
    parts::{self, Update},
    people,
    skeleton::Skeleton,
    theme,
};

const PLACEHOLDERS: usize = 4;

pub(super) fn open(ui: &mut Ui, cx: &Context, id: u32) {
    let dialog = cx.modals.show(ui, None, tr("view_staff_info"), 540.0);
    let mut cx = cx.clone();
    cx.clips.clear();
    let cx = cx.clipped_to(dialog.body.root);
    dialog.body.add(ui, |ui| {
        let results = slot(ui);
        load(ui, &cx, results, id);
    });
}

fn load(ui: &mut Ui, cx: &Context, results: NodeId, id: u32) {
    replace(ui, results, |ui| placeholders(ui, cx));
    let context = cx.clone();
    // The credits so far, with a line below them for what is still to come.
    let mut list: Option<(NodeId, NodeId)> = None;
    let mut shown = 0;
    parts::load(
        ui,
        cx,
        results,
        move |parts| async move {
            let staff = community::media_staff(id, |staff| parts.show(staff.to_vec()));
            tokio::time::timeout(Duration::from_secs(70), staff)
                .await
                .map_err(|_| tr("anilist_took_too_long").to_owned())?
        },
        move |ui, update| {
            let (entries, message) = match update {
                Update::Preview(entries) => (entries, Some(tr("loading_more").to_owned())),
                Update::Finished(Ok(entries)) if entries.is_empty() => {
                    replace(ui, results, |ui| {
                        label(ui, tr("no_staff_information_available_yet"))
                    });
                    return;
                }
                Update::Finished(Ok(entries)) => (entries, None),
                Update::Finished(Err(error)) => {
                    let target = list.map_or(results, |(_, more)| more);
                    let context = context.clone();
                    let retry = move |ui: &mut Ui| load(ui, &context, results, id);
                    let what = tr("anilist_load_failed");
                    replace(ui, target, |ui| {
                        if list.is_some() {
                            failure::note(ui, what, &error, |ui| failure::retry(ui, false, retry));
                        } else {
                            failure::page(ui, what, &error, |ui| failure::retry(ui, true, retry));
                        }
                    });
                    return;
                }
            };
            let (credits, more) = *list.get_or_insert_with(|| {
                let mut slots = None;
                replace(ui, results, |ui| slots = Some((slot(ui), slot(ui))));
                slots.unwrap_or((results, results))
            });
            ui.child_of(credits, |ui| {
                for staff in entries.into_iter().skip(shown) {
                    credit(ui, &context, staff);
                    shown += 1;
                }
            });
            replace(ui, more, |ui| {
                if let Some(message) = &message {
                    label(ui, message);
                }
            });
        },
    );
}

fn surface() -> Frame {
    Frame::new(Size::Fill, Size::Auto, theme::surface())
        .border(1.0, theme::border())
        .radius(theme::radius(10))
}

fn placeholders(ui: &mut Ui, cx: &Context) {
    let mut skeleton = Skeleton::default();
    let root = ui.stack(
        StackLayout::vertical(Size::Fill, Size::Auto).gap(8.0),
        |ui| {
            for _ in 0..PLACEHOLDERS {
                let card = ui.frame(surface());
                ui.child_of(card, |ui| {
                    ui.stack(
                        StackLayout::horizontal(Size::Fill, Size::Auto)
                            .padding(10.0)
                            .gap(10.0),
                        |ui| {
                            skeleton.block(ui, Size::Px(56.0), 78.0, 7);
                            ui.stack(
                                StackLayout::vertical(Size::Fill, Size::Auto).gap(10.0),
                                |ui| {
                                    skeleton.block(ui, Size::Percent(50.0), 14.0, 3);
                                    skeleton.block(ui, Size::Percent(30.0), 10.0, 3);
                                },
                            );
                        },
                    );
                });
            }
        },
    );
    skeleton.pulse(ui, root, &cx.settings, |_| true);
}

fn credit(ui: &mut Ui, cx: &Context, staff: Staff) {
    let card = ui.frame(surface());
    ui.child_of(card, |ui| {
        ui.stack(
            StackLayout::vertical(Size::Fill, Size::Auto)
                .padding(10.0)
                .gap(6.0),
            |ui| {
                ui.stack(
                    StackLayout::horizontal(Size::Fill, Size::Auto).gap(10.0),
                    |ui| {
                        cx.artwork(ui, staff.image.trim(), 56.0, 78.0);
                        ui.stack(
                            StackLayout::vertical(Size::Fill, Size::Auto).gap(3.0),
                            |ui| {
                                styled_text_block(ui, &staff.name, 16.0, |text| text.bold());
                                if !staff.native_name.is_empty() && staff.native_name != staff.name
                                {
                                    wrapped(ui, &staff.native_name);
                                }
                                if !staff.role.is_empty() {
                                    styled_text_block(ui, &staff.role, 13.0, |text| {
                                        text.color(theme::muted())
                                    });
                                }
                            },
                        );
                    },
                );
                if let Some(url) = profile_url(&staff.site_url) {
                    let notice = slot(ui);
                    let cx = cx.clone();
                    action(ui, tr("view_on_anilist"), 148.0, move |ui| {
                        links::open(ui, &cx, notice, url.clone());
                    });
                }
                let bio = staff.description;
                if !people::description(&bio).is_empty() {
                    let about = action_button(tr("about"), 126.0).build(ui);
                    let body = slot(ui);
                    let mut expanded = false;
                    let handle = about.clone();
                    about.set_on_click(ui, move |ui| {
                        expanded = !expanded;
                        handle.set_text(
                            ui,
                            if expanded {
                                tr("hide_bio")
                            } else {
                                tr("about")
                            },
                        );
                        replace(ui, body, |ui| {
                            if expanded {
                                markdown::with_spoilers(ui, &bio, None, |ui, raw| {
                                    wrapped(ui, &people::description(raw));
                                });
                            }
                        });
                    });
                }
            },
        );
    });
}

fn profile_url(raw: &str) -> Option<String> {
    let url = reqwest::Url::parse(raw).ok()?;
    if url.scheme() != "https"
        || !matches!(url.host_str(), Some("anilist.co" | "www.anilist.co"))
        || url.port().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return None;
    }
    let mut segments = url.path_segments()?;
    if segments.next()? != "staff" {
        return None;
    }
    let id = segments.next()?.parse::<u32>().ok().filter(|&id| id > 0)?;
    Some(format!("https://anilist.co/staff/{id}"))
}

#[cfg(test)]
mod tests {
    use super::profile_url;

    #[test]
    fn staff_profile_links_are_canonical_and_require_a_valid_credits_url() {
        assert_eq!(
            profile_url("https://anilist.co/staff/42/Name?tracking=1").as_deref(),
            Some("https://anilist.co/staff/42")
        );
        for url in [
            "http://anilist.co/staff/42",
            "https://anilist.co.example/staff/42",
            "https://anilist.co/character/42",
            "https://anilist.co/staff/0",
            "https://user@anilist.co/staff/42",
        ] {
            assert_eq!(profile_url(url), None, "{url}");
        }
    }
}
