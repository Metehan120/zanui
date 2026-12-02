//! Linux winit does not report the desktop color scheme. Use the settings portal
//! on both Wayland and X11, leaving other platforms on egui's native input path.
use ashpd::desktop::settings::{ColorScheme, Settings};
use eframe::egui;
use futures_util::StreamExt;
use std::time::Duration;

const KEY: &str = "zanui.portal-color-scheme";

#[derive(Clone, Copy, Default)]
struct Preference(Option<egui::Theme>);

pub(super) fn theme(ctx: &egui::Context) -> Option<egui::Theme> {
    ctx.data(|data| data.get_temp::<Preference>(egui::Id::unique(KEY)))
        .and_then(|preference| preference.0)
}

fn publish(ctx: &egui::Context, scheme: ColorScheme) {
    let theme = match scheme {
        ColorScheme::PreferDark => Some(egui::Theme::Dark),
        ColorScheme::PreferLight => Some(egui::Theme::Light),
        ColorScheme::NoPreference => None,
    };
    ctx.data_mut(|data| data.insert_temp(egui::Id::unique(KEY), Preference(theme)));
    ctx.request_repaint();
}

pub(super) struct Monitor(tokio::task::JoinHandle<()>);

impl Monitor {
    pub(super) fn start(ctx: egui::Context, runtime: &tokio::runtime::Runtime) -> Self {
        Self(runtime.spawn(async move {
            loop {
                if let Err(error) = watch(&ctx).await {
                    eprintln!("Desktop theme portal unavailable: {error}; retrying in 30s");
                }
                publish(&ctx, ColorScheme::NoPreference);
                tokio::time::sleep(Duration::from_secs(30)).await;
            }
        }))
    }
}

impl Drop for Monitor {
    fn drop(&mut self) {
        self.0.abort();
    }
}

async fn watch(ctx: &egui::Context) -> ashpd::Result<()> {
    // Subscribe before reading so a startup change cannot be missed.
    let (settings, mut changes, initial) = tokio::time::timeout(Duration::from_secs(10), async {
        let settings = Settings::new().await?;
        let changes = settings.receive_color_scheme_changed().await?;
        let initial = settings.color_scheme().await?;
        Ok::<_, ashpd::Error>((settings, changes, initial))
    })
    .await
    .map_err(|_| {
        ashpd::Error::from(std::io::Error::new(
            std::io::ErrorKind::TimedOut,
            "theme portal timed out",
        ))
    })??;
    publish(ctx, initial);
    while let Some(scheme) = changes.next().await {
        publish(ctx, scheme);
    }
    drop(settings);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use zanui::backend::settings::{ThemeMode, ThemePalette};

    #[test]
    fn portal_updates_system_palette_without_changing_explicit_modes() {
        let ctx = egui::Context::default();
        for (scheme, expected) in [
            (ColorScheme::PreferLight, ThemePalette::light()),
            (ColorScheme::PreferDark, ThemePalette::default()),
            (ColorScheme::NoPreference, ThemePalette::default()),
        ] {
            publish(&ctx, scheme);
            assert_eq!(
                crate::frontend::theme::palette_for(ThemeMode::System, &ctx),
                expected
            );
            assert_eq!(
                crate::frontend::theme::palette_for(ThemeMode::Light, &ctx),
                ThemePalette::light()
            );
            assert_eq!(
                crate::frontend::theme::palette_for(ThemeMode::Dark, &ctx),
                ThemePalette::default()
            );
        }
    }
}
