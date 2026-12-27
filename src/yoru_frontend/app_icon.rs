//! The icon of the window, for its title bar and the taskbar.

use std::{cell::Cell, rc::Rc};

use yoru::{
    Ui,
    winit::icon::{Icon, RgbaIcon},
};

const PICTURE: &[u8] = include_bytes!("../../docs/icons/zanui-256.png");

/// Call in setup. The window opens after that, so this waits until it first draws.
///
/// Some Linux desktops only take the icon from `linux/zanui.desktop`.
pub(super) fn install(ui: &mut Ui) {
    let hook = Rc::new(Cell::new(None));
    let remove = hook.clone();
    hook.set(Some(ui.add_on_draw(move |ui| {
        // SAFETY: only sets the icon, which Yoru does not use.
        let Some(window) = (unsafe { ui.raw_window() }) else {
            return;
        };
        if let Some(icon) = icon() {
            #[cfg(target_os = "windows")]
            {
                use yoru::winit::platform::windows::WindowExtWindows;
                window.set_taskbar_icon(Some(icon.clone()));
            }
            window.set_window_icon(Some(icon));
        }
        if let Some(hook) = remove.take() {
            ui.remove_on_draw(hook);
        }
    })));
}

fn icon() -> Option<Icon> {
    let picture = image::load_from_memory(PICTURE).ok()?.into_rgba8();
    let (width, height) = picture.dimensions();
    let icon = RgbaIcon::new(picture.into_raw(), width, height).ok()?;
    Some(icon.into())
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_icon_can_be_read() {
        assert!(super::icon().is_some());
    }
}
