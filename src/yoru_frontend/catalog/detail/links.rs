use yoru::{
    NodeId, Ui,
    input::{MouseButton, MouseEvent, MouseKind},
    utils::{Area, Vec2},
};
use zanui::backend::cache::{AnimePage, MediaKind};

use crate::yoru_frontend::catalog::{Context, action, media_id, replace, slot, wrapped};

pub(in crate::yoru_frontend::catalog) fn context_anchor(event: &MouseEvent) -> Option<Area> {
    released_inside(event, MouseButton::Right).then(|| Area::new(event.cursor, Vec2::ZERO))
}

pub(in crate::yoru_frontend::catalog) fn released_inside(
    event: &MouseEvent,
    button: MouseButton,
) -> bool {
    event.kind == MouseKind::Release(button)
        && Area::new(Vec2::ZERO, event.size).contains(event.local)
}

/// Native text clicks are delivered on press. Let the viewport distinguish a
/// click from a drag before opening links or a disclosure on the detail page.
pub(in crate::yoru_frontend::catalog) fn on_text_click(
    ui: &mut Ui,
    node: NodeId,
    click: impl Fn(&mut Ui, NodeId) + 'static,
) {
    let click = std::rc::Rc::new(click);
    if let Some(mut text) = ui.text_mut(node) {
        text.set_on_click(move |ui, _| {
            let click = click.clone();
            crate::yoru_frontend::drag_scroll::click(ui, node, move |ui| click(ui, node));
        });
    }
}

fn media_path(kind: Option<MediaKind>) -> &'static str {
    if kind == Some(MediaKind::Manga) {
        "manga"
    } else {
        "anime"
    }
}

pub(in crate::yoru_frontend::catalog) fn anilist(page: &AnimePage) -> Option<String> {
    let id = media_id(page.id)?;
    Some(format!(
        "https://anilist.co/{}/{id}",
        media_path(page.media_type)
    ))
}

pub(in crate::yoru_frontend::catalog) fn anilist_actions(
    ui: &mut Ui,
    cx: &Context,
    url: &str,
    width: f32,
) {
    // The status line sits below the buttons, so it is created last and read by the handlers.
    let notice: std::rc::Rc<std::cell::Cell<Option<NodeId>>> = Default::default();
    let context = cx.clone();
    let target = url.to_owned();
    let line = notice.clone();
    action(ui, "View on AniList ↗", width, move |ui| {
        if let Some(node) = line.get() {
            open(ui, &context, node, target.clone());
        }
    });
    let target = url.to_owned();
    let line = notice.clone();
    action(ui, "Copy AniList link", width, move |ui| {
        if let Some(node) = line.get() {
            copy(ui, node, &target)
        }
    });
    notice.set(Some(slot(ui)));
}

pub(in crate::yoru_frontend::catalog) fn copy(ui: &mut Ui, notice: NodeId, url: &str) {
    let copied = yoru::clipboard::set(url);
    replace(ui, notice, |ui| {
        if copied {
            wrapped(ui, "AniList link copied.");
        } else {
            wrapped(ui, &format!("Could not copy the link: {url}"));
        }
    });
}

pub(in crate::yoru_frontend::catalog) fn open(
    ui: &mut Ui,
    cx: &Context,
    notice: NodeId,
    url: String,
) {
    cx.task(
        ui,
        notice,
        async move {
            tokio::task::spawn_blocking(move || {
                #[cfg(target_os = "macos")]
                let mut command = std::process::Command::new("open");
                #[cfg(target_os = "windows")]
                let mut command = {
                    let mut command = std::process::Command::new("rundll32.exe");
                    command.arg("url.dll,FileProtocolHandler");
                    command
                };
                #[cfg(not(any(target_os = "macos", target_os = "windows")))]
                let mut command = std::process::Command::new("xdg-open");
                command
                    .arg(&url)
                    .status()
                    .is_ok_and(|status| status.success())
                    .then_some(())
                    .ok_or(url)
            })
            .await
        },
        move |ui, result| {
            replace(ui, notice, |ui| match result {
                Ok(Ok(())) => (),
                Ok(Err(url)) => wrapped(ui, &format!("Could not open your browser. Link: {url}")),
                Err(error) => wrapped(ui, &format!("Could not open the link: {error}")),
            });
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_use_canonical_hosts_and_media_kind_instead_of_the_payload_url() {
        let mut page = AnimePage {
            id: 42,
            media_type: Some(MediaKind::Manga),
            url: "https://other.example/anime/99".into(),
            ..Default::default()
        };
        assert_eq!(
            anilist(&page).as_deref(),
            Some("https://anilist.co/manga/42")
        );
        page.media_type = None;
        assert_eq!(
            anilist(&page).as_deref(),
            Some("https://anilist.co/anime/42")
        );
        page.id = i32::MAX as usize + 1;
        assert!(anilist(&page).is_none());
    }

    #[test]
    fn context_menu_only_opens_on_secondary_release_inside_target() {
        let mut event = MouseEvent {
            kind: MouseKind::Press(MouseButton::Right),
            cursor: Vec2::new(40.0, 50.0),
            local: Vec2::new(4.0, 5.0),
            size: Vec2::new(20.0, 20.0),
        };
        assert!(context_anchor(&event).is_none());
        event.kind = MouseKind::Release(MouseButton::Left);
        assert!(context_anchor(&event).is_none());
        event.kind = MouseKind::Release(MouseButton::Right);
        assert_eq!(context_anchor(&event).unwrap().pos, event.cursor);
        event.local = Vec2::new(21.0, 5.0);
        assert!(context_anchor(&event).is_none());
    }
}
