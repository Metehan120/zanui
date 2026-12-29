//! `zanui_theme.json`: a theme written by hand, which is read again whenever it is saved.

use std::{
    cell::{Cell, RefCell},
    io::{ErrorKind, Read, Write},
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard, PoisonError},
    time::{Duration, SystemTime},
};

use serde::{Deserialize, Deserializer, de::Error as _};
use tokio::{runtime::Runtime, sync::Notify, time};
use yoru::Waker;
use zanui::{
    backend::settings::{Settings, SettingsStore, ThemePalette},
    persistence::replace_local_file,
};

use super::{i18n::tr, theme};

pub(super) const NAME: &str = "zanui_theme.json";
pub(super) const GUIDE: &str = "https://github.com/Metehan120/zanui/blob/master/THEME.md";
const MAX_BYTES: u64 = 64 * 1024;
const MAX_RADIUS: u32 = 40;
const MAX_BORDER: f32 = 4.0;
const MAX_BLUR: u32 = 60;
/// How often the file is looked at while it is in use.
const LOOK_AGAIN: Duration = Duration::from_secs(1);
/// Editors can write a file in several steps.
const SETTLE: Duration = Duration::from_millis(120);

/// A color as `#RRGGBB` or `#RRGGBBAA`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Ink(pub(super) [u8; 4]);

impl<'de> Deserialize<'de> for Ink {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        super::workspace::parse_color(&text)
            .map(Self)
            .ok_or_else(|| D::Error::custom(tr("theme_file_bad_color").replace("{color}", &text)))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Base {
    Dark,
    Light,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(super) struct Colors {
    background: Option<Ink>,
    sidebar: Option<Ink>,
    surface: Option<Ink>,
    text: Option<Ink>,
    muted: Option<Ink>,
    accent: Option<Ink>,
    logo: Option<Ink>,
    gold: Option<Ink>,
    pub(super) border: Option<Ink>,
    pub(super) card: Option<Ink>,
    pub(super) button: Option<Ink>,
    pub(super) button_hover: Option<Ink>,
    pub(super) input: Option<Ink>,
    pub(super) selection: Option<Ink>,
    pub(super) scroll_bar: Option<Ink>,
    pub(super) danger: Option<Ink>,
    pub(super) dim: Option<Ink>,
    pub(super) shadow: Option<Ink>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Radii {
    small: Option<u32>,
    control: Option<u32>,
    card: Option<u32>,
    dialog: Option<u32>,
    window: Option<u32>,
}

/// How far what floats over the page blurs it, in pixels. 0 is solid.
#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(super) struct Glass {
    pub(super) dialogs: Option<u32>,
    pub(super) menus: Option<u32>,
    pub(super) notifications: Option<u32>,
    pub(super) sidebar: Option<u32>,
    /// How much of its own color goes over that, in percent.
    pub(super) opacity: Option<u32>,
}

impl Glass {
    pub(super) const BLUR: u32 = 24;
    pub(super) const OPACITY: u32 = 75;
}

/// What is not in the file, or `null`, stays as Appearance has it.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(super) struct ThemeFile {
    /// Only there to lead people to the guide.
    help: Option<String>,
    base: Option<Base>,
    pub(super) colors: Colors,
    radius: Radii,
    pub(super) glass: Glass,
    pub(super) border_width: Option<f32>,
    pub(super) font: Option<String>,
}

impl ThemeFile {
    fn parse(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() as u64 > MAX_BYTES {
            return Err(tr("palette_too_large").into());
        }
        // Some editors on Windows start a file with this mark.
        let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
        let file: Self = serde_json::from_slice(bytes).map_err(|error| error.to_string())?;
        let Radii {
            small,
            control,
            card,
            dialog,
            window,
        } = file.radius;
        let radii = [small, control, card, dialog, window];
        if radii
            .into_iter()
            .flatten()
            .any(|radius| radius > MAX_RADIUS)
        {
            return Err(tr("theme_file_bad_radius").replace("{max}", &MAX_RADIUS.to_string()));
        }
        if file
            .border_width
            .is_some_and(|width| !(0.0..=MAX_BORDER).contains(&width))
        {
            return Err(tr("theme_file_bad_border").replace("{max}", &MAX_BORDER.to_string()));
        }
        let Glass {
            dialogs,
            menus,
            notifications,
            sidebar,
            opacity,
        } = file.glass;
        if [dialogs, menus, notifications, sidebar]
            .into_iter()
            .flatten()
            .any(|blur| blur > MAX_BLUR)
        {
            return Err(tr("theme_file_bad_blur").replace("{max}", &MAX_BLUR.to_string()));
        }
        if opacity.is_some_and(|opacity| opacity > 100) {
            return Err(tr("theme_file_bad_opacity").into());
        }
        Ok(file)
    }

    /// The colors of the file over those of the settings.
    pub(super) fn palette(&self, settings: ThemePalette) -> ThemePalette {
        let base = match self.base {
            None => settings,
            Some(Base::Dark) => ThemePalette::default(),
            Some(Base::Light) => ThemePalette::light(),
        };
        let or = |ink: Option<Ink>, base| ink.map_or(base, |ink| ink.0);
        let colors = &self.colors;
        ThemePalette {
            background: or(colors.background, base.background),
            sidebar: or(colors.sidebar, base.sidebar),
            surface: or(colors.surface, base.surface),
            text: or(colors.text, base.text),
            muted: or(colors.muted, base.muted),
            accent: or(colors.accent, base.accent),
            logo: or(colors.logo, base.logo),
            border: or(colors.border, base.border),
            gold: or(colors.gold, base.gold),
        }
    }

    /// The radius for what has `soft` with soft corners. Sizes in between keep their proportion.
    pub(super) fn radius(&self, soft: u32) -> Option<u32> {
        let (radius, usual) = match soft {
            0..=7 => (self.radius.small, SMALL),
            8..=11 => (self.radius.control, CONTROL),
            12..=15 => (self.radius.card, CARD),
            16..=23 => (self.radius.dialog, DIALOG),
            _ => (self.radius.window, WINDOW),
        };
        radius.map(|radius| (soft * radius + usual / 2) / usual)
    }
}

const SMALL: u32 = 6;
const CONTROL: u32 = 8;
const CARD: u32 = 12;
const DIALOG: u32 = 16;
const WINDOW: u32 = 24;

/// A file that looks like the app does right now.
fn template(font: &str) -> String {
    let palette = theme::palette();
    let hex = |[r, g, b, a]: [u8; 4]| {
        if a == 255 {
            format!("\"#{r:02X}{g:02X}{b:02X}\"")
        } else {
            format!("\"#{r:02X}{g:02X}{b:02X}{a:02X}\"")
        }
    };
    let colors = [
        ("background", palette.background),
        ("sidebar", palette.sidebar),
        ("surface", palette.surface),
        ("text", palette.text),
        ("muted", palette.muted),
        ("accent", palette.accent),
        ("logo", palette.logo),
        ("gold", palette.gold),
        ("border", theme::bytes(theme::border())),
    ]
    .map(|(name, color)| format!("    \"{name}\": {}", hex(color)));
    let derived = [
        "card",
        "button",
        "button_hover",
        "input",
        "selection",
        "scroll_bar",
        "danger",
        "dim",
        "shadow",
    ]
    .map(|name| format!("    \"{name}\": null"));
    let radii = [
        ("small", SMALL),
        ("control", CONTROL),
        ("card", CARD),
        ("dialog", DIALOG),
        ("window", WINDOW),
    ]
    .map(|(name, soft)| format!("    \"{name}\": {}", theme::radius(soft)));
    let glass = [
        ("dialogs", Glass::BLUR),
        ("menus", Glass::BLUR),
        ("notifications", Glass::BLUR),
        ("sidebar", Glass::BLUR),
        ("opacity", Glass::OPACITY),
    ]
    .map(|(name, value)| format!("    \"{name}\": {value}"));
    let font = serde_json::to_string(font).expect("a string is always JSON");
    format!(
        "{{\n  \"help\": \"{GUIDE}\",\n  \"base\": null,\n  \"colors\": {{\n{},\n{}\n  }},\n  \
         \"radius\": {{\n{}\n  }},\n  \"glass\": {{\n{}\n  }},\n  \"border_width\": 1,\n  \"font\": {font}\n}}\n",
        colors.join(",\n"),
        derived.join(",\n"),
        radii.join(",\n"),
        glass.join(",\n"),
    )
}

pub(super) fn path() -> Result<PathBuf, String> {
    Ok(SettingsStore::open()?.path().with_file_name(NAME))
}

fn create(path: &Path, template: &str) -> Result<(), String> {
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder).map_err(|error| error.to_string())?;
    }
    match std::fs::File::create_new(path) {
        Ok(mut file) => file
            .write_all(template.as_bytes())
            .map_err(|error| error.to_string()),
        // One from before is not touched.
        Err(error) if error.kind() == ErrorKind::AlreadyExists => Ok(()),
        Err(error) => Err(error.to_string()),
    }
}

fn read(path: &Path) -> (String, News) {
    let mut bytes = Vec::new();
    let read =
        std::fs::File::open(path).and_then(|file| file.take(MAX_BYTES + 1).read_to_end(&mut bytes));
    let news = match read {
        Ok(_) => ThemeFile::parse(&bytes).map_or_else(News::Failed, News::Loaded),
        Err(error) if error.kind() == ErrorKind::NotFound => News::Missing,
        Err(error) => News::Failed(error.to_string()),
    };
    (as_text(&bytes), news)
}

/// The text of another theme file, whether it works or not.
pub(super) fn import(path: &Path) -> Result<String, String> {
    let error = |error: std::io::Error| error.to_string();
    // Anything else, like a pipe, might never end.
    if !std::fs::metadata(path).map_err(error)?.is_file() {
        return Err(tr("theme_file_not_text").into());
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .and_then(|file| file.take(MAX_BYTES + 1).read_to_end(&mut bytes))
        .map_err(error)?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(tr("palette_too_large").into());
    }
    if std::str::from_utf8(&bytes).is_err() {
        return Err(tr("theme_file_not_text").into());
    }
    Ok(as_text(&bytes))
}

/// The file as the editor can hold it, which has no tabs.
fn as_text(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    text.trim_start_matches('\u{feff}')
        .replace("\r\n", "\n")
        .replace('\t', "  ")
}

#[derive(Debug)]
enum News {
    Loaded(ThemeFile),
    Failed(String),
    Missing,
}

/// How the file is doing, for Settings.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) enum Status {
    #[default]
    Off,
    Used,
    /// The last version that worked stays in use.
    Failed(String),
    Missing,
}

thread_local! {
    static ON: Cell<bool> = const { Cell::new(false) };
    static STATUS: RefCell<Status> = const { RefCell::new(Status::Off) };
    /// What the file says.
    static TEXT: RefCell<String> = const { RefCell::new(String::new()) };
    /// What was typed in the editor but not saved. It is still there after a visit elsewhere.
    static DRAFT: RefCell<Option<String>> = const { RefCell::new(None) };
}

pub(super) fn status() -> Status {
    STATUS.with_borrow(Clone::clone)
}

pub(super) fn text() -> String {
    TEXT.with_borrow(Clone::clone)
}

/// Whether nothing changed since. Asked on every draw, so it copies nothing.
pub(super) fn is_still(text: &str, status: &Status) -> bool {
    TEXT.with_borrow(|now| now == text) && STATUS.with_borrow(|now| now == status)
}

pub(super) fn draft() -> Option<String> {
    DRAFT.with_borrow(Clone::clone)
}

pub(super) fn set_draft(draft: Option<String>) {
    DRAFT.set(draft);
}

/// What is wrong with a text, if anything.
pub(super) fn check(text: &str) -> Result<(), String> {
    ThemeFile::parse(text.as_bytes()).map(drop)
}

/// Writes the text if it works. The next draw has the new look.
pub(super) fn save(text: &str) -> Result<(), String> {
    let file = ThemeFile::parse(text.as_bytes())?;
    let path = path()?;
    // A link stays a link, for those who keep their settings somewhere else.
    let path = path.canonicalize().unwrap_or(path);
    replace_local_file(&path, text.as_bytes()).map_err(|error| error.to_string())?;
    TEXT.set(text.to_owned());
    DRAFT.set(None);
    shared().news = Some((text.to_owned(), News::Loaded(file)));
    Ok(())
}

/// A file that looks like the settings say, without the one in use.
pub(super) fn fresh(settings: &Settings) -> String {
    theme::without_file(|| {
        theme::apply(theme::resolve(settings, theme::system_light()));
        template(&settings.look.font)
    })
}

/// What the watcher and the window tell each other.
struct Shared {
    /// What to write if there is no file. `None` while the file is not used.
    wanted: Option<String>,
    /// Changes whenever the file is turned on or off.
    turn: u64,
    /// The file's text and what became of it.
    news: Option<(String, News)>,
}

static SHARED: Mutex<Shared> = Mutex::new(Shared {
    wanted: None,
    turn: 0,
    news: None,
});
static WAKE: Notify = Notify::const_new();

fn shared() -> MutexGuard<'static, Shared> {
    SHARED.lock().unwrap_or_else(PoisonError::into_inner)
}

fn turn(on: bool, font: &str) {
    ON.set(on);
    let wanted = on.then(|| template(font));
    let mut shared = shared();
    shared.wanted = wanted;
    shared.turn += 1;
    shared.news = None;
    drop(shared);
    WAKE.notify_one();
}

/// Call before the first draw, so that it already has the theme.
pub(super) fn start(runtime: &Runtime, waker: Waker, on: bool, font: &str) {
    if on {
        // Before the file replaces it, so that a new one is like Appearance.
        turn(true, font);
        if let Ok(path) = path()
            && let (text, News::Loaded(file)) = read(&path)
        {
            TEXT.set(text);
            theme::set_file(Some(file));
            STATUS.set(Status::Used);
        }
    }
    runtime.spawn(watch(waker));
}

/// Turns the file on or off and takes what was read since. The change is true if the app looks
/// different now, and the error is there once for each version that doesn't work.
pub(super) fn follow(on: bool, font: &str) -> (bool, Option<String>) {
    let mut changed = false;
    if ON.get() != on {
        turn(on, font);
        if !on {
            STATUS.set(Status::Off);
            return (theme::set_file(None), None);
        }
    }
    let news = shared().news.take();
    let mut failed = None;
    let news = news.map(|(text, news)| {
        TEXT.set(text);
        news
    });
    match news {
        None => (),
        Some(News::Loaded(file)) => {
            changed = theme::set_file(Some(file));
            STATUS.set(Status::Used);
        }
        Some(News::Missing) => {
            changed = theme::set_file(None);
            STATUS.set(Status::Missing);
        }
        Some(News::Failed(error)) => {
            STATUS.set(Status::Failed(error.clone()));
            failed = Some(error);
        }
    }
    (changed, failed)
}

/// When the file was written and how long it is. `None` if it isn't there.
type Stamp = Option<(Option<SystemTime>, u64)>;

fn stamp(path: &Path) -> Stamp {
    let file = std::fs::metadata(path).ok()?;
    Some((file.modified().ok(), file.len()))
}

async fn watch(waker: Waker) {
    let mut seen: Option<(u64, Stamp)> = None;
    loop {
        let (wanted, turn) = {
            let shared = shared();
            (shared.wanted.clone(), shared.turn)
        };
        let Some(template) = wanted else {
            WAKE.notified().await;
            continue;
        };
        let last = seen.filter(|(at, _)| *at == turn).map(|(_, stamp)| stamp);
        let look = tokio::task::spawn_blocking(move || look(&template, last)).await;
        if let Ok(Some((stamp, news))) = look {
            let mut shared = shared();
            if shared.turn == turn {
                seen = Some((turn, stamp));
                shared.news = Some(news);
                drop(shared);
                waker.request_redraw();
            }
        }
        let _ = time::timeout(LOOK_AGAIN, WAKE.notified()).await;
    }
}

/// Reads the file if it isn't as it was `last` time, and makes it if there was no last time.
fn look(template: &str, last: Option<Stamp>) -> Option<(Stamp, (String, News))> {
    let path = match path() {
        Ok(path) => path,
        Err(error) => {
            let news = (String::new(), News::Failed(error));
            return last.is_none().then_some((None, news));
        }
    };
    if last.is_none()
        && let Err(error) = create(&path, template)
    {
        return Some((stamp(&path), (String::new(), News::Failed(error))));
    }
    let mut now = stamp(&path);
    if last == Some(now) {
        return None;
    }
    if last.is_some() {
        loop {
            std::thread::sleep(SETTLE);
            let next = stamp(&path);
            if next == now {
                break;
            }
            now = next;
        }
    }
    Some((now, read(&path)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_file_looks_like_the_app_already_does() {
        theme::apply(ThemePalette::light());
        let border = theme::bytes(theme::border());
        let file = ThemeFile::parse(template("Noto \"Sans\"").as_bytes()).unwrap();
        assert_eq!(
            file.palette(ThemePalette::default()).text,
            ThemePalette::light().text
        );
        assert_eq!(file.colors.border, Some(Ink(border)));
        assert_eq!(file.colors.card, None);
        assert_eq!(file.font.as_deref(), Some("Noto \"Sans\""));
        for soft in [5, 6, 7, 8, 9, 10, 12, 14, 16, 24] {
            assert_eq!(file.radius(soft), Some(soft));
        }
        theme::apply(ThemePalette::default());
    }

    #[test]
    fn starting_over_ignores_the_file_in_use_and_keeps_it() {
        theme::apply(ThemePalette::default());
        let settings = Settings::default();
        let plain = fresh(&settings);
        let file = ThemeFile::parse(br##"{"colors": {"text": "#010203"}, "radius": {"card": 1}}"##);
        theme::set_file(Some(file.unwrap()));
        theme::apply(theme::resolve(&settings, false));
        assert_eq!(fresh(&settings), plain);
        assert_eq!(theme::radius(12), 1);
        assert_eq!(theme::palette().text, [1, 2, 3, 255]);
        theme::set_file(None);
        theme::apply(ThemePalette::default());
        assert_eq!(as_text(b"\xef\xbb\xbf{\r\n\t\"a\""), "{\n  \"a\"");
    }

    #[test]
    fn what_is_left_out_stays_and_mistakes_are_named() {
        let file = ThemeFile::parse(
            br##"{"base": "light", "colors": {"accent": "#112233"}, "radius": {"card": 0}}"##,
        )
        .unwrap();
        let palette = file.palette(ThemePalette::default());
        assert_eq!(palette.accent, [0x11, 0x22, 0x33, 255]);
        assert_eq!(palette.background, ThemePalette::light().background);
        assert_eq!((file.radius(12), file.radius(8)), (Some(0), None));
        assert_eq!(ThemeFile::parse(b"{}"), Ok(ThemeFile::default()));

        for (text, names) in [
            (r##"{"colors": {"acent": "#112233"}}"##, "acent"),
            (r#"{"colors": {"accent": "pinkish"}}"#, "pinkish"),
            (r#"{"radius": {"card": 900}}"#, "40"),
            (r#"{"border_width": -1}"#, "4"),
            (r#"{"glass": {"menus": 61}}"#, "60"),
            (r#"{"glass": {"opacity": 101}}"#, "100"),
            ("{\n  \"base\": \"dark\"\n  \"font\": \"\"\n}", "line 3"),
        ] {
            let error = ThemeFile::parse(text.as_bytes()).unwrap_err();
            assert!(error.contains(names), "{error}");
        }
    }

    #[test]
    fn an_old_file_is_kept_and_a_change_is_noticed() {
        let mut nonce = [0; 8];
        getrandom::fill(&mut nonce).unwrap();
        let dir = std::env::temp_dir().join(format!("zanui-theme-{:x}", u64::from_le_bytes(nonce)));
        let path = dir.join(NAME);
        assert!(matches!(read(&path).1, News::Missing));
        create(&path, "{}").unwrap();
        create(&path, "something else").unwrap();
        assert!(matches!(read(&path).1, News::Loaded(_)));
        let before = stamp(&path);
        std::fs::write(&path, "{ broken").unwrap();
        assert_ne!(stamp(&path), before);
        assert!(matches!(read(&path).1, News::Failed(_)));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_import_takes_any_text_but_nothing_else() {
        let folder =
            std::env::temp_dir().join(format!("zanui-theme-import-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join("theme.json");
        std::fs::write(&path, "\u{feff}{\r\n\t\"font\": 1\r\n}").unwrap();
        assert_eq!(import(&path).unwrap(), "{\n  \"font\": 1\n}");
        std::fs::write(&path, [0xff, 0xd8, 0xff]).unwrap();
        assert!(import(&path).is_err());
        std::fs::write(&path, vec![b' '; MAX_BYTES as usize + 1]).unwrap();
        assert!(import(&path).is_err());
        assert!(import(&folder).is_err());
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
