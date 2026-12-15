//! Native, retained manga reader. The shell owns navigation; this module owns
//! the reader subtree, including its input and asynchronous completions.

use crate::yoru_frontend::theme;
mod discovery;
mod online;
mod pages;
mod progress;
mod recovery;
mod store;

use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    future::Future,
    ops::Bound::{Excluded, Unbounded},
    path::PathBuf,
    rc::Rc,
    sync::Arc,
};

use tokio::sync::watch;
use yoru::{
    HookId, NodeId, Ui,
    input::{ElementState, Key, NamedKey},
    layout::StackLayout,
    raw_elements::frame::Frame,
    utils::{Color, Size, Vec2},
    widgets::{DropdownHandle, Panel, Text, Toggle, ToggleHandle},
};
use zanui::backend::{
    chapters::{ChapterDiscovery, ChapterManga},
    local_manga::{LocalManga, SourceKind},
};

use super::{Context, Route, action, heading, i18n::tr, label, row};
pub(super) use online::provider_preferences;
use online::{Browse, Buffer, Choice, Release, Request};
use pages::{Mode, Source, View};
use recovery::Recovery;
use store::{Fit, Media, Preference, Preferences, ProgressFailures, Save};

const FITS: [Fit; 3] = [Fit::Page, Fit::Width, Fit::Zoom];
const CLEAR: Color = Color::rgba(0, 0, 0, 0);

pub(super) fn mount(ui: &mut Ui, cx: &Context, parent: NodeId, route: &Route) {
    let (id, manual, online) = match route {
        Route::Reader(id) => (*id, false, false),
        Route::OnlineReader(id) => (*id, false, true),
        Route::ManualReader(id) => (*id, true, false),
        _ => return,
    };
    ui.child_of(parent, |ui| match Media::new(id, manual) {
        Ok(media) => Reader::mount(ui, cx, media, id, online),
        Err(error) => {
            heading(ui, tr("read_manga"));
            label(ui, &error);
            let cx = cx.clone();
            action(ui, tr("back"), 72.0, move |ui| cx.back(ui));
        }
    });
}

fn toolbar(ui: &mut Ui, content: impl FnOnce(&mut Ui)) -> NodeId {
    Panel::new(Size::Fill, Size::Auto, theme::surface())
        .radius(12)
        .border(1.0, theme::border())
        .build(ui, |ui| {
            ui.stack(
                StackLayout::vertical(Size::Fill, Size::Auto)
                    .padding(10.0)
                    .gap(6.0),
                content,
            );
        })
}

#[derive(Clone)]
struct Reader(Rc<RefCell<State>>);

struct State {
    cx: Context,
    media: Media,
    id: u32,
    start_online: bool,
    nodes: Option<Nodes>,
    view: Option<View>,
    manga: Option<ChapterManga>,
    preferences: Preferences,
    source_panel: bool,
    browse: Option<Browse>,
    provider_failure: Option<(Request, String)>,
    query: String,
    confirmation: Option<LinkEdit>,
    discovery: Option<Arc<ChapterDiscovery>>,
    discovery_conflicts: Arc<[String]>,
    link_number: String,
    active: Option<Active>,
    page: usize,
    jump: Option<usize>,
    failed: BTreeMap<usize, String>,
    flight: Option<Flight>,
    buffer: Buffer,
    serial: u64,
    marked: Option<usize>,
    activity: Option<progress::Activity>,
    work: bool,
    note: String,
    settings_read_error: Option<String>,
    recovery: Recovery,
    progress_failures: ProgressFailures,
    status: String,
    caption: String,
    window: Vec2,
    transients: Rc<RefCell<Transients>>,
}

#[derive(Default)]
struct Transients {
    fit: Option<DropdownHandle>,
    sources: Option<DropdownHandle>,
    fullscreen: Option<bool>,
}

struct Nodes {
    root: NodeId,
    title: NodeId,
    caption: NodeId,
    status: NodeId,
    panel: NodeId,
    toolbars: [NodeId; 2],
    fullscreen_actions: NodeId,
    rtl: ToggleHandle,
    buffering: NodeId,
    retry_progress: NodeId,
    retry_preferences: NodeId,
}

struct Flight {
    serial: u64,
    page: usize,
    _cancel: watch::Sender<()>,
}

#[derive(Clone)]
enum Active {
    Local { chapter: u32, source: LocalManga },
    Online(Release),
}

impl Active {
    fn count(&self) -> usize {
        match self {
            Self::Local { source, .. } => source.page_count,
            Self::Online(release) => release.pages.len(),
        }
    }

    fn source(&self) -> Source {
        match self {
            Self::Local { source, .. } => Source::Local(source.clone()),
            Self::Online(release) => Source::Remote(release.pages.clone()),
        }
    }

    fn title(&self) -> String {
        match self {
            Self::Local { chapter, .. } => format!("Chapter {chapter}"),
            Self::Online(release) => release.label.clone(),
        }
    }
}

#[derive(Clone)]
struct LinkEdit {
    chapter: u32,
    expected: Option<LocalManga>,
    selected: Option<(SourceKind, PathBuf)>,
}

impl Reader {
    fn mount(ui: &mut Ui, cx: &Context, media: Media, id: u32, online: bool) {
        let reader = Self(Rc::new(RefCell::new(State {
            cx: cx.clone(),
            media,
            id,
            start_online: online,
            nodes: None,
            view: None,
            manga: None,
            preferences: Preferences::default(),
            source_panel: false,
            browse: None,
            provider_failure: None,
            query: String::new(),
            confirmation: None,
            discovery: None,
            discovery_conflicts: Arc::default(),
            link_number: "1".into(),
            active: None,
            page: 0,
            jump: None,
            failed: BTreeMap::new(),
            flight: None,
            buffer: Buffer::default(),
            serial: 0,
            marked: None,
            activity: None,
            work: false,
            note: String::new(),
            settings_read_error: None,
            recovery: Recovery::default(),
            progress_failures: ProgressFailures::default(),
            status: String::new(),
            caption: String::new(),
            window: Vec2::ZERO,
            transients: Rc::new(RefCell::new(Transients::default())),
        })));
        let root = ui.frame(Frame::new(Size::Fill, Size::Fill, CLEAR));
        ui.child_of(root, |ui| {
            ui.stack(
                StackLayout::vertical(Size::Fill, Size::Fill)
                    .padding(12.0)
                    .gap(8.0),
                |ui| {
                    let mut title = root;
                    let header = toolbar(ui, |ui| {
                        ui.stack(
                            StackLayout::horizontal(Size::Fill, Size::Auto)
                                .gap(8.0)
                                .align(yoru::layout::Align::Center),
                            |ui| {
                                reader.button(ui, tr("back"), 74.0, Self::back);
                                title = theme::text(tr("read_manga"))
                                    .bold()
                                    .font_size(20.0)
                                    .width(Size::Fill)
                                    .wrap(yoru::utils::Wrap::None)
                                    .ellipsis()
                                    .build(ui);
                                reader.button(ui, tr("source"), 92.0, Self::toggle_sources);
                                reader.button(ui, tr("fullscreen"), 116.0, Self::toggle_fullscreen);
                            },
                        );
                    });
                    let (mut fit, mut rtl) = (None, None);
                    let (mut buffering, mut retry_progress, mut retry_preferences) =
                        (root, root, root);
                    let (mut caption, mut status) = (root, root);
                    let controls = toolbar(ui, |ui| {
                        row(ui, |ui| {
                            reader.button(ui, tr("page"), 72.0, |r, ui| r.step(ui, false));
                            reader.button(ui, tr("reader_page"), 72.0, |r, ui| r.step(ui, true));
                            let r = reader.clone();
                            theme::input(100.0)
                                .placeholder(tr("reader_page_2"))
                                .clear_on_submit(true)
                                .on_submit(move |ui, value| r.jump(ui, value))
                                .build(ui);
                            reader.button(ui, tr("reader_chapter"), 86.0, |r, ui| {
                                r.step_chapter(ui, false, false)
                            });
                            reader.button(ui, tr("reader_chapter_2"), 86.0, |r, ui| {
                                r.step_chapter(ui, true, false)
                            });
                            let r = reader.clone();
                            theme::input(104.0)
                                .placeholder(tr("chapter"))
                                .clear_on_submit(true)
                                .on_submit(move |ui, value| r.jump_chapter(ui, value))
                                .build(ui);
                        });
                        row(ui, |ui| {
                            reader.button(ui, tr("webtoon"), 96.0, Self::toggle_webtoon);
                            let weak = Rc::downgrade(&reader.0);
                            fit = Some(
                                theme::dropdown(
                                    [tr("fit_page"), tr("fit_width"), tr("zoom")],
                                    112.0,
                                )
                                .selected(0)
                                .on_change(move |ui, index| {
                                    if let Some(r) = weak.upgrade() {
                                        Self(r).fit(ui, FITS[index]);
                                    }
                                })
                                .build(ui),
                            );
                            reader.button(ui, "−", 36.0, |r, ui| r.zoom(ui, 1.0 / 1.2));
                            reader.button(ui, "+", 36.0, |r, ui| r.zoom(ui, 1.2));
                            reader.button(ui, tr("retry_page"), 100.0, Self::retry);
                        });
                        row(ui, |ui| {
                            let r = reader.clone();
                            rtl = Some(
                                Toggle::new()
                                    .on(true)
                                    .on_change(move |ui, enabled| r.set_rtl(ui, enabled))
                                    .build(ui),
                            );
                            label(ui, tr("right_to_left"));
                            buffering = ui.stack(
                                StackLayout::horizontal(Size::Auto, Size::Auto)
                                    .gap(8.0)
                                    .visible(false),
                                |ui| {
                                    let r = reader.clone();
                                    Toggle::new()
                                        .on(provider_preferences::download_ahead())
                                        .on_change(move |ui, enabled| {
                                            provider_preferences::set_download_ahead(enabled);
                                            r.tick(ui);
                                        })
                                        .build(ui);
                                    label(ui, tr("online_reader_download_ahead"));
                                },
                            );
                        });
                        caption = theme::text("").font_size(13.0).visible(false).build(ui);
                        status = theme::text("")
                            .font_size(13.0)
                            .color(theme::muted())
                            .width(Size::Fill)
                            .height(Size::Auto)
                            .visible(false)
                            .build(ui);
                        retry_progress = ui.stack(
                            StackLayout::horizontal(Size::Fill, Size::Auto).visible(false),
                            |ui| {
                                reader.button(ui, tr("retry_saving_progress"), 162.0, |r, ui| {
                                    r.retry_saves(ui, true)
                                });
                                reader.button(ui, "Discard unsaved progress", 190.0, |r, ui| {
                                    r.discard_saves(ui, true)
                                });
                            },
                        );
                        retry_preferences = ui.stack(
                            StackLayout::horizontal(Size::Fill, Size::Auto).visible(false),
                            |ui| {
                                reader.button(
                                    ui,
                                    tr("retry_saving_reader_settings"),
                                    208.0,
                                    |r, ui| r.retry_saves(ui, false),
                                );
                                reader.button(ui, "Discard unsaved settings", 190.0, |r, ui| {
                                    r.discard_saves(ui, false)
                                });
                            },
                        );
                    });
                    let panel = ui.stack(
                        StackLayout::vertical(Size::Fill, Size::Auto)
                            .gap(7.0)
                            .visible(false),
                        |_| {},
                    );
                    let mut frame = View::frame();
                    let r = reader.clone();
                    frame.set_on_key(move |ui, _, key| r.key(ui, key));
                    let r = reader.clone();
                    let view = View::mount(ui, frame.visible(false), move |ui, delta| {
                        if !ui.ctrl() || !delta.is_finite() || delta == 0.0 {
                            return false;
                        }
                        r.zoom(ui, (-delta * 0.004).clamp(-1.0, 1.0).exp());
                        true
                    });
                    crate::yoru_frontend::drag_scroll::vertical(view.viewport);
                    let mut overlay = Frame::new(
                        Size::Px(292.0),
                        Size::Px(48.0),
                        theme::alpha(theme::surface(), 230),
                    )
                    .at(Vec2::new(12.0, 12.0))
                    .radius(10)
                    .border(1.0, theme::border());
                    overlay.geometry.layer = 4;
                    overlay.visible = false;
                    let mut fullscreen_actions = root;
                    ui.child_of(root, |ui| {
                        fullscreen_actions = ui.frame(overlay);
                        ui.child_of(fullscreen_actions, |ui| {
                            ui.stack(
                                StackLayout::horizontal(Size::Fill, Size::Fill)
                                    .padding(yoru::layout::Padding::symmetric(8.0, 0.0))
                                    .gap(8.0)
                                    .align(yoru::layout::Align::Center),
                                |ui| {
                                    reader.button(ui, tr("show_controls"), 134.0, |r, ui| {
                                        r.set_toolbars_hidden(ui, false)
                                    });
                                    reader.button(
                                        ui,
                                        tr("exit_fullscreen"),
                                        134.0,
                                        Self::restore_fullscreen,
                                    );
                                },
                            );
                        });
                    });
                    let mut s = reader.0.borrow_mut();
                    s.nodes = Some(Nodes {
                        root,
                        title,
                        caption,
                        status,
                        panel,
                        toolbars: [header, controls],
                        fullscreen_actions,
                        rtl: rtl.unwrap(),
                        buffering,
                        retry_progress,
                        retry_preferences,
                    });
                    s.transients.borrow_mut().fit = fit;
                    s.view = Some(view);
                },
            );
        });
        let r = reader.clone();
        ui.on_update(root, move |ui, _| r.tick(ui));
        // Dropdown overlays and fullscreen belong to the window rather than the
        // subtree. Dispose of them even when the shell navigates away directly.
        let transients = reader.0.borrow().transients.clone();
        let handle = Rc::new(Cell::<Option<HookId>>::new(None));
        let hook_id = handle.clone();
        let hook = ui.add_on_draw(move |ui| {
            if ui.root_of(root).is_some() {
                return;
            }
            let mut transients = transients.borrow_mut();
            for dropdown in [transients.fit.take(), transients.sources.take()]
                .into_iter()
                .flatten()
            {
                dropdown.close(ui);
            }
            if let Some(previous) = transients.fullscreen.take() {
                ui.set_fullscreen(previous);
            }
            if let Some(id) = hook_id.take() {
                ui.remove_on_draw(id);
            }
        });
        handle.set(Some(hook));
        reader.open(ui);
    }

    fn button(&self, ui: &mut Ui, title: &str, width: f32, f: impl Fn(&Self, &mut Ui) + 'static) {
        let r = self.clone();
        // Never clip a caption, whatever language it is in.
        let fitted = ui
            .text_width(title, 13.0, yoru::utils::Font::Default)
            .map_or(width, |text| width.max(text.ceil() + 30.0));
        action(ui, title, fitted, move |ui| f(&r, ui));
    }

    fn task<T: Send + 'static>(
        &self,
        ui: &mut Ui,
        future: impl Future<Output = T> + Send + 'static,
        apply: impl FnOnce(&Self, &mut Ui, T) + 'static,
    ) {
        let (cx, scope) = {
            let s = self.0.borrow();
            (s.cx.clone(), s.nodes.as_ref().unwrap().root)
        };
        let reader = Rc::downgrade(&self.0);
        cx.task(ui, scope, future, move |ui, result| {
            if let Some(r) = reader.upgrade()
                && ui.root_of(scope).is_some()
            {
                apply(&Self(r), ui, result);
            }
        });
    }

    fn work<T: Send + 'static>(
        &self,
        ui: &mut Ui,
        caption: &str,
        task: impl Future<Output = Result<T, String>> + Send + 'static,
        apply: impl FnOnce(&Self, &mut Ui, T) + 'static,
    ) {
        {
            let mut s = self.0.borrow_mut();
            if s.work {
                return;
            }
            s.work = true;
            s.note = caption.to_owned();
        }
        self.status(ui);
        self.task(ui, task, move |r, ui, result| {
            {
                let mut s = r.0.borrow_mut();
                s.work = false;
                s.note.clear();
            }
            match result {
                Ok(result) => apply(r, ui, result),
                Err(error) => r.0.borrow_mut().note = error,
            }
            r.status(ui);
        });
    }

    fn open(&self, ui: &mut Ui) {
        let (media, id, online) = {
            let s = self.0.borrow();
            (s.media, s.id, s.start_online)
        };
        self.work(
            ui,
            tr("waiting_to_open_this_title"),
            store::open(media, id),
            move |r, ui, (manga, preferences)| {
                let wanted = {
                    let mut s = r.0.borrow_mut();
                    match preferences {
                        Ok(preferences) => s.preferences = preferences,
                        Err(error) => {
                            s.settings_read_error =
                                Some(format!("Could not load reader settings: {error}"))
                        }
                    }
                    s.query = manga.title.clone();
                    let nodes = s.nodes.as_ref().unwrap();
                    Text::set_text(ui, nodes.title, &manga.title);
                    nodes.rtl.set_on(ui, s.preferences.rtl);
                    if let Some(fit) = &s.transients.borrow().fit {
                        fit.set_selected(ui, FITS.iter().position(|f| *f == s.preferences.fit));
                    }
                    s.preferences.last_chapters.get(&s.media.key).copied()
                };
                if online {
                    let mut s = r.0.borrow_mut();
                    let request = s
                        .preferences
                        .online_resume
                        .get(&media.key)
                        .cloned()
                        .map_or(Request::Providers, |saved| {
                            Request::Resume(saved, provider_preferences::all_ages_only())
                        });
                    s.manga = Some(manga);
                    s.source_panel = true;
                    drop(s);
                    r.browse_task(ui, request);
                } else {
                    r.set_local(ui, manga, wanted);
                }
            },
        );
    }

    fn set_local(&self, ui: &mut Ui, manga: ChapterManga, wanted: Option<u32>) {
        let chapter = wanted
            .filter(|chapter| manga.chapters.contains_key(chapter))
            .or_else(|| manga.chapters.keys().next().copied());
        self.0.borrow_mut().manga = Some(manga);
        if let Some(chapter) = chapter {
            self.local_chapter(ui, chapter, None);
        } else {
            self.set_active(ui, None, 0);
            self.0.borrow_mut().source_panel = true;
        }
        self.panel(ui);
    }

    fn local_chapter(&self, ui: &mut Ui, chapter: u32, page: Option<usize>) {
        let source = self
            .0
            .borrow()
            .manga
            .as_ref()
            .and_then(|m| m.chapters.get(&chapter))
            .cloned();
        if let Some(source) = source {
            let page = page.unwrap_or(source.page);
            self.0.borrow_mut().link_number = chapter.to_string();
            self.set_active(ui, Some(Active::Local { chapter, source }), page);
        }
    }

    fn set_active(&self, ui: &mut Ui, active: Option<Active>, page: usize) {
        {
            let mut s = self.0.borrow_mut();
            s.active = active;
            s.page = page;
            s.jump = Some(page);
            s.marked = None;
            s.activity = None;
            s.flight = None;
            s.buffer.reset();
            s.failed.clear();
            s.source_panel = false;
            s.confirmation = None;
            s.view.as_mut().unwrap().clear(ui);
        }
        self.panel(ui);
        self.tick(ui);
        self.focus_view(ui);
    }

    fn focus_view(&self, ui: &mut Ui) {
        let s = self.0.borrow();
        if !s.source_panel && s.active.is_some() {
            ui.focus(s.view.as_ref().unwrap().viewport);
        }
    }

    fn tick(&self, ui: &mut Ui) {
        let save;
        let request;
        let activity;
        {
            let mut s = self.0.borrow_mut();
            let mut view = s.view.take().unwrap();
            let viewport = view.viewport;
            let window = ui.window_size();
            let reading = !s.source_panel && s.active.is_some();
            let was_visible = ui.frame_mut(viewport).is_some_and(|f| f.visible);
            if was_visible != reading {
                if let Some(mut f) = ui.frame_mut(viewport) {
                    f.visible = reading;
                }
                if !reading {
                    view.park(ui, s.page);
                    if ui.focused() == Some(viewport) {
                        ui.blur();
                    }
                }
            }
            if s.window != window || was_visible != reading {
                s.window = window;
                // on_update runs before layout. Repaint once more after layout to pick up the
                // measured width after resize or when revealing the viewer.
                super::motion::after_layout(ui, viewport, |ui, viewport| ui.repaint(viewport));
            }
            if !reading {
                s.flight = None;
                s.buffer.reset();
                s.view = Some(view);
                drop(s);
                self.status(ui);
                return;
            }
            // A hidden viewport can still have its old size until the next layout.
            if !was_visible {
                s.view = Some(view);
                drop(s);
                self.status(ui);
                return;
            }
            let mode = Mode {
                fit: s.preferences.fit,
                zoom: s.preferences.zoom,
                webtoon: s.preferences.webtoon_manga.contains(&s.media.key),
            };
            let count = s.active.as_ref().unwrap().count();
            if let Some(page) = view.refresh(ui, mode, count, s.jump) {
                s.page = page;
                s.jump = None;
            }
            let page = s.page;
            activity = match (s.active.as_ref(), view.activity(ui)) {
                (Some(Active::Local { chapter, .. }), Some(finished))
                    if s.id <= i32::MAX as u32 =>
                {
                    let next = progress::Activity {
                        chapter: *chapter,
                        finished,
                    };
                    if s.activity.is_some_and(|old| {
                        old.chapter == next.chapter && (old.finished || !finished)
                    }) {
                        None
                    } else {
                        s.activity = Some(next);
                        Some((next, s.id, s.cx.clone(), s.nodes.as_ref().unwrap().root))
                    }
                }
                _ => None,
            };
            save = if view.has(page) && s.marked != Some(page) {
                s.marked = Some(page);
                s.record(page)
            } else {
                None
            };
            if s.flight
                .as_ref()
                .is_some_and(|flight| !view.visible.contains(&flight.page))
            {
                s.flight = None;
            }
            request = if s.flight.is_none() {
                std::iter::once(page)
                    .chain(view.visible.clone())
                    .find(|p| {
                        view.visible.contains(p) && !view.has(*p) && !s.failed.contains_key(p)
                    })
                    .map(|page| {
                        s.serial = s.serial.wrapping_add(1);
                        let (send, recv) = watch::channel(());
                        s.flight = Some(Flight {
                            serial: s.serial,
                            page,
                            _cancel: send,
                        });
                        let max_edge = ui
                            .gpu()
                            .map(|(device, _)| device.limits().max_texture_dimension_2d)
                            .unwrap_or(4096);
                        (
                            s.serial,
                            page,
                            s.active.as_ref().unwrap().source(),
                            mode.webtoon,
                            max_edge,
                            recv,
                        )
                    })
            } else {
                None
            };
            let ready = s.flight.is_none() && view.has(page);
            let State {
                active,
                buffer,
                cx,
                failed,
                ..
            } = &mut *s;
            // Only an active, host-approved release can fetch pages in the background.
            if let Some(Active::Online(release)) = active {
                buffer.schedule(
                    cx.runtime.handle(),
                    &cx.waker,
                    &release.pages,
                    page,
                    ready,
                    |target| !view.has(target) && !failed.contains_key(&target),
                );
            }
            s.view = Some(view);
        }
        if let Some(save) = save {
            self.save(ui, save);
        }
        if let Some((activity, id, cx, scope)) = activity {
            let reader = self.clone();
            let write =
                super::workspace::submit_library(cx.runtime.handle(), move || activity.write(id));
            cx.task(
                ui,
                scope,
                super::workspace::completed(write),
                move |ui, result| {
                    if let Err(error) = result {
                        reader.0.borrow_mut().note =
                            format!("Could not update library progress: {error}");
                        reader.status(ui);
                    }
                },
            );
        }
        if let Some((serial, page, source, webtoon, max_edge, cancel)) = request {
            self.task(
                ui,
                pages::decode(source, page, webtoon, max_edge, cancel),
                move |r, ui, result| {
                    // A scroll may have changed after the last draw. Check eligibility
                    // before uploading; outdated work must not repopulate the viewer.
                    r.tick(ui);
                    {
                        let mut s = r.0.borrow_mut();
                        if !s
                            .flight
                            .as_ref()
                            .is_some_and(|flight| flight.serial == serial)
                        {
                            return;
                        }
                        s.flight = None;
                        let result = result.and_then(|image| match image {
                            Some(image) => s.view.as_mut().unwrap().install(ui, page, image),
                            None => Ok(()),
                        });
                        if let Err(error) = result {
                            s.failed.insert(page, error);
                        }
                    }
                    r.tick(ui);
                },
            );
        }
        self.status(ui);
    }

    fn status(&self, ui: &mut Ui) {
        let mut s = self.0.borrow_mut();
        let (status_id, caption_id) = {
            let n = s.nodes.as_ref().unwrap();
            (n.status, n.caption)
        };
        let webtoon = s.preferences.webtoon_manga.contains(&s.media.key);
        let caption = if let Some(active) = &s.active {
            format!(
                "{}  ·  Page {} / {}  ·  {}",
                active.title(),
                s.page + 1,
                active.count(),
                if webtoon { tr("webtoon") } else { "Paged" }
            )
        } else {
            String::new()
        };
        let mut status = s.note.clone();
        if !s.source_panel {
            let error = s.failed.get_key_value(&s.page).or_else(|| {
                let visible = &s.view.as_ref().unwrap().visible;
                s.failed.range(visible.clone()).next()
            });
            if let Some((page, error)) = error {
                if !status.is_empty() {
                    status.push('\n');
                }
                status.push_str(&format!("Page {}: {error}", page + 1));
            } else if status.is_empty() && s.flight.is_some() {
                status = tr("loading_page").into();
            }
        }
        let mut append = |message: &str| {
            if !status.is_empty() {
                status.push('\n');
            }
            status.push_str(message);
        };
        if let Some(error) = &s.settings_read_error {
            append(error);
        }
        let (mut progress, mut preferences) = (false, false);
        for (index, (target, save, error)) in s.recovery.errors().enumerate() {
            progress |= target.is_progress();
            preferences |= !target.is_progress();
            if index < 2 {
                append(&format!("Could not save {}: {error}", save.description()));
            } else if index == 2 {
                append("More reader changes are unsaved.");
            }
        }
        let nodes = s.nodes.as_ref().unwrap();
        for (id, visible) in [
            (nodes.retry_progress, progress),
            (nodes.retry_preferences, preferences),
            (nodes.buffering, matches!(s.active, Some(Active::Online(_)))),
        ] {
            if let Some(mut stack) = ui.stack_mut(id)
                && stack.visible != visible
            {
                stack.visible = visible;
            }
        }
        if status != s.status {
            Text::set_text(ui, status_id, &status);
            s.status = status;
        }
        if caption != s.caption {
            Text::set_text(ui, caption_id, &caption);
            s.caption = caption;
        }
        // Empty lines must not reserve a row in the toolbar.
        for (id, empty) in [
            (status_id, s.status.is_empty()),
            (caption_id, s.caption.is_empty()),
        ] {
            if let Some(mut text) = ui.text_mut(id)
                && text.visible == empty
            {
                text.visible = !empty;
            }
        }
    }

    fn save(&self, ui: &mut Ui, save: Save) {
        let (result, target, serial) = {
            let mut s = self.0.borrow_mut();
            let (target, serial) = s.recovery.start(save.clone());
            let result = store::queue(&s.cx.runtime, s.media, save, s.progress_failures.clone());
            (result, target, serial)
        };
        self.task(ui, result, move |r, ui, result| {
            let result = result.unwrap_or_else(|_| Err("Reader store worker stopped".into()));
            r.0.borrow_mut().recovery.finish(target, serial, result);
            r.status(ui);
        });
    }

    fn discard_saves(&self, ui: &mut Ui, progress: bool) {
        self.0.borrow_mut().recovery.discard(progress);
        self.status(ui);
    }

    fn retry_saves(&self, ui: &mut Ui, progress: bool) {
        let saves = self.0.borrow().recovery.retry(progress);
        for mut save in saves {
            {
                let s = self.0.borrow();
                save.keep_current_bookmark(&s.preferences, s.media);
            }
            self.save(ui, save);
        }
        self.status(ui);
    }

    fn set_rtl(&self, ui: &mut Ui, enabled: bool) {
        let mut s = self.0.borrow_mut();
        if s.manga.is_none() {
            s.nodes.as_ref().unwrap().rtl.set_on(ui, s.preferences.rtl);
            return;
        }
        s.preferences.rtl = enabled;
        drop(s);
        self.save(ui, Save::Preference(Preference::Rtl(enabled)));
        self.focus_view(ui);
    }

    fn fit(&self, ui: &mut Ui, fit: Fit) {
        let mut s = self.0.borrow_mut();
        if s.manga.is_none() || s.preferences.fit == fit {
            return;
        }
        s.preferences.fit = fit;
        drop(s);
        self.save(ui, Save::Preference(Preference::Fit(fit)));
        self.tick(ui);
    }

    fn zoom(&self, ui: &mut Ui, factor: f32) {
        let (zoom, fit) = {
            let mut s = self.0.borrow_mut();
            if s.active.is_none() || s.source_panel {
                return;
            }
            let fit = (s.preferences.fit != Fit::Zoom).then_some(Fit::Zoom);
            let start = if fit.is_some() {
                s.view
                    .as_ref()
                    .and_then(|view| view.displayed_scale(s.page))
                    .unwrap_or(s.preferences.zoom)
            } else {
                s.preferences.zoom
            };
            let zoom = (start * factor).clamp(0.1, 4.0);
            if fit.is_none() && zoom == s.preferences.zoom {
                return;
            }
            s.preferences.zoom = zoom;
            if let Some(fit) = fit {
                s.preferences.fit = fit;
            }
            (s.preferences.zoom, fit)
        };
        if let Some(fit) = fit {
            if let Some(handle) = self.0.borrow().transients.borrow().fit.as_ref() {
                handle.set_selected(ui, FITS.iter().position(|&value| value == fit));
            }
            self.save(ui, Save::Preference(Preference::Fit(fit)));
        }
        self.save(ui, Save::Preference(Preference::Zoom(zoom)));
        self.tick(ui);
        self.focus_view(ui);
    }

    fn toggle_webtoon(&self, ui: &mut Ui) {
        let enabled = {
            let mut s = self.0.borrow_mut();
            if s.manga.is_none() {
                return;
            }
            let key = s.media.key;
            let enabled = if s.preferences.webtoon_manga.remove(&key) {
                false
            } else {
                s.preferences.webtoon_manga.insert(key);
                true
            };
            let page = s.page;
            s.jump = Some(page);
            s.view.as_mut().unwrap().park(ui, page);
            enabled
        };
        self.save(ui, Save::Preference(Preference::Webtoon(enabled)));
        self.tick(ui);
    }

    fn retry(&self, ui: &mut Ui) {
        if self.0.borrow().manga.is_none() {
            self.open(ui);
            return;
        }
        let mut s = self.0.borrow_mut();
        let page = s.page;
        if s.failed.remove(&page).is_none() {
            let visible = s.view.as_ref().unwrap().visible.clone();
            if let Some(page) = s.failed.range(visible).next().map(|(&page, _)| page) {
                s.failed.remove(&page);
            }
        }
        s.buffer.reset();
        drop(s);
        self.tick(ui);
    }

    fn jump(&self, ui: &mut Ui, value: &str) {
        let count = self.0.borrow().active.as_ref().map_or(0, Active::count);
        let page = value
            .trim()
            .parse::<usize>()
            .ok()
            .and_then(|p| p.checked_sub(1))
            .filter(|&p| p < count);
        if let Some(page) = page {
            self.jump_to(ui, page);
        } else if count > 0 {
            self.0.borrow_mut().note = format!("Enter a page number from 1 to {count}");
            self.status(ui);
        }
    }

    fn jump_to(&self, ui: &mut Ui, page: usize) {
        {
            let mut s = self.0.borrow_mut();
            if s.source_panel {
                return;
            }
            s.jump = Some(page);
            if !s.work {
                s.note.clear();
            }
        }
        self.tick(ui);
        self.focus_view(ui);
    }

    fn step(&self, ui: &mut Ui, forward: bool) {
        let (page, active) = {
            let s = self.0.borrow();
            if s.source_panel {
                return;
            }
            (s.page, s.active.clone())
        };
        let Some(active) = active else {
            return;
        };
        let next = if forward {
            (page + 1 < active.count()).then_some(page + 1)
        } else {
            page.checked_sub(1)
        };
        if let Some(next) = next {
            self.jump_to(ui, next);
            return;
        }
        self.step_chapter(ui, forward, !forward);
    }

    // Moves to the neighbouring chapter; `at_end` lands on its last page.
    fn step_chapter(&self, ui: &mut Ui, forward: bool, at_end: bool) {
        let active = {
            let s = self.0.borrow();
            if s.source_panel {
                return;
            }
            s.active.clone()
        };
        match active {
            Some(Active::Local { chapter, .. }) => {
                let next = self
                    .0
                    .borrow()
                    .manga
                    .as_ref()
                    .and_then(|manga| {
                        let chapters = &manga.chapters;
                        if forward {
                            chapters.range((Excluded(chapter), Unbounded)).next()
                        } else {
                            chapters.range((Unbounded, Excluded(chapter))).next_back()
                        }
                    })
                    .map(|(&chapter, source)| {
                        (
                            chapter,
                            if at_end {
                                source.page_count.saturating_sub(1)
                            } else {
                                0
                            },
                        )
                    });
                if let Some((chapter, page)) = next {
                    self.local_chapter(ui, chapter, Some(page));
                }
            }
            Some(Active::Online(release)) => {
                if let Some(request) = release.adjacent(forward) {
                    self.0.borrow_mut().source_panel = true;
                    self.panel(ui);
                    self.tick(ui);
                    self.browse_task(ui, request);
                }
            }
            None => {}
        }
    }

    fn jump_chapter(&self, ui: &mut Ui, value: &str) {
        let Ok(number) = value.trim().parse::<u32>() else {
            self.0.borrow_mut().note = "Enter a chapter number".into();
            self.status(ui);
            return;
        };
        let active = self.0.borrow().active.clone();
        match active {
            Some(Active::Local { .. }) => {
                let known = self
                    .0
                    .borrow()
                    .manga
                    .as_ref()
                    .is_some_and(|m| m.chapters.contains_key(&number));
                if known {
                    self.local_chapter(ui, number, Some(0));
                } else {
                    self.0.borrow_mut().note = format!("Chapter {number} is not available");
                    self.status(ui);
                }
            }
            Some(Active::Online(release)) => {
                // Online chapters are addressed by their position in the list.
                let request = match release.browse_back.as_deref() {
                    Some(Browse::Chapters {
                        provider,
                        title,
                        chapters,
                    }) => number
                        .checked_sub(1)
                        .and_then(|i| chapters.get(i as usize))
                        .map(|chapter| {
                            Request::Resolve(
                                provider.clone(),
                                title.clone(),
                                chapters.clone(),
                                chapter.clone(),
                            )
                        }),
                    _ => None,
                };
                if let Some(request) = request {
                    self.0.borrow_mut().source_panel = true;
                    self.panel(ui);
                    self.tick(ui);
                    self.browse_task(ui, request);
                } else {
                    self.0.borrow_mut().note = format!("Chapter {number} is not available");
                    self.status(ui);
                }
            }
            None => {}
        }
    }

    fn key(&self, ui: &mut Ui, event: &yoru::input::KeyEvent) {
        if event.state != ElementState::Pressed || ui.shortcut() {
            return;
        }
        let rtl = self.0.borrow().preferences.rtl;
        match &event.logical_key {
            Key::Named(NamedKey::ArrowLeft) => self.step(ui, rtl),
            Key::Named(NamedKey::ArrowRight) => self.step(ui, !rtl),
            key if matches!(key, Key::Named(NamedKey::PageDown | NamedKey::PageUp))
                || matches!(key, Key::Character(text) if text.as_str() == " ") =>
            {
                let forward = event.logical_key != Key::Named(NamedKey::PageUp) && !ui.shift();
                let moved = self
                    .0
                    .borrow()
                    .view
                    .as_ref()
                    .unwrap()
                    .scroll_by(ui, if forward { 0.9 } else { -0.9 });
                if moved {
                    self.tick(ui);
                } else {
                    self.step(ui, forward);
                }
            }
            Key::Character(key)
                if key.eq_ignore_ascii_case("h") && !event.repeat && ui.is_fullscreen() =>
            {
                let first = self.0.borrow().nodes.as_ref().unwrap().toolbars[0];
                let hidden = ui.frame_mut(first).is_some_and(|frame| frame.visible);
                self.set_toolbars_hidden(ui, hidden);
            }
            Key::Named(NamedKey::F11) if !event.repeat => self.toggle_fullscreen(ui),
            Key::Named(NamedKey::Escape) if !event.repeat => self.restore_fullscreen(ui),
            _ => {}
        }
    }

    fn toggle_fullscreen(&self, ui: &mut Ui) {
        let transients = self.0.borrow().transients.clone();
        let previous = ui.is_fullscreen();
        let target = {
            let mut transients = transients.borrow_mut();
            if let Some(restore) = transients.fullscreen.take() {
                restore
            } else {
                transients.fullscreen = Some(previous);
                !previous
            }
        };
        ui.set_fullscreen(target);
        if !target {
            self.set_toolbars_hidden(ui, false);
        }
        self.focus_view(ui);
    }

    fn set_toolbars_hidden(&self, ui: &mut Ui, hidden: bool) {
        let s = self.0.borrow();
        let nodes = s.nodes.as_ref().unwrap();
        if let Some(mut overlay) = ui.frame_mut(nodes.fullscreen_actions) {
            overlay.visible = hidden;
        }
        for id in nodes.toolbars {
            if let Some(mut frame) = ui.frame_mut(id) {
                frame.visible = !hidden;
            }
        }
        let viewport = s.view.as_ref().unwrap().viewport;
        super::motion::after_layout(ui, viewport, |ui, viewport| ui.repaint(viewport));
        drop(s);
        self.focus_view(ui);
    }

    fn restore_fullscreen(&self, ui: &mut Ui) {
        let previous = self.0.borrow().transients.borrow_mut().fullscreen.take();
        if let Some(previous) = previous {
            ui.set_fullscreen(previous);
            self.set_toolbars_hidden(ui, false);
        }
    }

    fn back(&self, ui: &mut Ui) {
        self.restore_fullscreen(ui);
        let cx = self.0.borrow().cx.clone();
        cx.back(ui);
    }

    fn toggle_sources(&self, ui: &mut Ui) {
        {
            let mut s = self.0.borrow_mut();
            if s.manga.is_none() || s.work {
                return;
            }
            s.source_panel = !s.source_panel;
            s.confirmation = None;
            s.note.clear();
        }
        self.panel(ui);
        self.tick(ui);
        self.focus_view(ui);
    }

    fn panel(&self, ui: &mut Ui) {
        let (panel, shown, browser, confirm, discovery) = {
            let s = self.0.borrow();
            if let Some(dropdown) = s.transients.borrow_mut().sources.take() {
                dropdown.close(ui);
            }
            (
                s.nodes.as_ref().unwrap().panel,
                s.source_panel,
                s.browse.clone(),
                s.confirmation.clone(),
                s.discovery.clone(),
            )
        };
        ui.clear_children(panel);
        if let Some(mut stack) = ui.stack_mut(panel) {
            stack.visible = shown;
        }
        if !shown {
            return;
        }
        ui.child_of(panel, |ui| {
            toolbar(ui, |ui| self.panel_body(ui, confirm, browser, discovery));
        });
    }

    fn panel_body(
        &self,
        ui: &mut Ui,
        confirm: Option<LinkEdit>,
        browser: Option<Browse>,
        discovery: Option<Arc<ChapterDiscovery>>,
    ) {
        {
            if let Some(edit) = confirm {
                heading(
                    ui,
                    if edit.selected.is_some() {
                        "Replace chapter link?"
                    } else {
                        "Unlink chapter?"
                    },
                );
                label(
                    ui,
                    &format!(
                        "Chapter {} will lose its saved page. Source files will not be changed.",
                        edit.chapter
                    ),
                );
                row(ui, |ui| {
                    self.button(ui, "Confirm", 90.0, move |r, ui| {
                        r.edit_link(ui, edit.clone())
                    });
                    self.button(ui, tr("cancel"), 82.0, |r, ui| {
                        r.0.borrow_mut().confirmation = None;
                        r.panel(ui);
                    });
                });
            } else if let Some(browser) = browser {
                self.provider_panel(ui, browser);
            } else if let Some(scan) = discovery {
                self.discovery_panel(ui, &scan);
            } else {
                self.local_panel(ui);
            }
        }
    }

    fn local_panel(&self, ui: &mut Ui) {
        let (chapters, number, resume, conflicts) = {
            let s = self.0.borrow();
            (
                s.manga
                    .as_ref()
                    .map(|m| m.chapters.keys().copied().collect::<Vec<_>>())
                    .unwrap_or_default(),
                s.link_number.clone(),
                s.preferences.online_resume.get(&s.media.key).cloned(),
                s.discovery_conflicts.clone(),
            )
        };
        heading(ui, tr("local_chapter_setup"));
        label(
            ui,
            "Choose a series folder to preview chapters before linking them. For example: Series/1/001.jpg, Series/Chapter 2/raw/001.jpg, or Series/Series - Chapter 3.cbz.",
        );
        self.button(ui, tr("discover_chapters"), 164.0, Self::pick_discovery);
        if !conflicts.is_empty() {
            discovery::conflicts_panel(ui, &conflicts);
        }
        if chapters.is_empty() {
            label(ui, tr("reader_supported_chapter_sources"));
        } else {
            let reader = Rc::downgrade(&self.0);
            let dropdown = theme::dropdown(
                chapters.iter().map(|chapter| format!("Chapter {chapter}")),
                240.0,
            )
            .placeholder(tr("select_chapter"))
            .on_change(move |ui, index| {
                if let Some(r) = reader.upgrade() {
                    let reader = Self(r);
                    reader.reset_source_choice(ui);
                    let busy = reader.0.borrow().work;
                    if !busy {
                        reader.local_chapter(ui, chapters[index], None);
                    }
                }
            })
            .build(ui);
            self.0.borrow().transients.borrow_mut().sources = Some(dropdown);
        }
        ui.stack(
            StackLayout::horizontal(Size::Fill, Size::Auto)
                .align(yoru::layout::Align::Center)
                .gap(8.0),
            |ui| {
                theme::text(tr("chapter"))
                    .width(Size::Auto)
                    .selectable(false)
                    .color(theme::muted())
                    .build(ui);
                let r = self.clone();
                let input = theme::input(84.0)
                    .on_change(move |_, value| r.0.borrow_mut().link_number = value.into())
                    .build(ui);
                input.set_text(ui, &number);
                self.button(ui, tr("associate_folder"), 101.0, |r, ui| {
                    r.pick_link(ui, SourceKind::Folder)
                });
                self.button(ui, tr("associate_cbz_zip"), 117.0, |r, ui| {
                    r.pick_link(ui, SourceKind::Cbz)
                });
            },
        );
        row(ui, |ui| {
            self.button(ui, tr("remove_selected_chapter"), 80.0, Self::unlink);
            self.button(ui, tr("reload_chapters"), 112.0, Self::reload);
        });
        if let Some(saved) = resume {
            row(ui, |ui| {
                self.button(ui, tr("resume_reading"), 134.0, move |r, ui| {
                    r.browse_task(
                        ui,
                        Request::Resume(saved.clone(), provider_preferences::all_ages_only()),
                    )
                });
            });
        }
    }

    fn link_target(&self, ui: &mut Ui) -> Option<(u32, Option<LocalManga>)> {
        let mut s = self.0.borrow_mut();
        if s.work {
            return None;
        }
        let chapter = s.link_number.trim().parse::<u32>();
        if let (Ok(chapter), Some(manga)) = (chapter, s.manga.as_ref()) {
            Some((chapter, manga.chapters.get(&chapter).cloned()))
        } else {
            s.note = tr("enter_a_non_negative_whole_chapter_number").into();
            drop(s);
            self.status(ui);
            None
        }
    }

    fn pick_link(&self, ui: &mut Ui, kind: SourceKind) {
        let Some((chapter, expected)) = self.link_target(ui) else {
            return;
        };
        self.work(
            ui,
            tr("manga_plugins_picking"),
            async move {
                let dialog = rfd::AsyncFileDialog::new();
                let file = match kind {
                    SourceKind::Folder => {
                        dialog
                            .set_title(tr("select_a_chapter_image_folder"))
                            .pick_folder()
                            .await
                    }
                    SourceKind::Cbz => {
                        dialog
                            .set_title(tr("select_a_chapter_cbz_or_zip_file"))
                            .add_filter("CBZ/ZIP", &["cbz", "zip"])
                            .pick_file()
                            .await
                    }
                };
                Ok(file.map(|file| (kind, file.path().to_path_buf())))
            },
            move |r, ui, selected| {
                if selected.is_none() {
                    return;
                }
                let edit = LinkEdit {
                    chapter,
                    expected,
                    selected,
                };
                if edit.expected.is_some() {
                    r.0.borrow_mut().confirmation = Some(edit);
                    r.panel(ui);
                } else {
                    r.edit_link(ui, edit);
                }
            },
        );
    }

    fn unlink(&self, ui: &mut Ui) {
        let Some((chapter, expected)) = self.link_target(ui) else {
            return;
        };
        if expected.is_none() {
            self.0.borrow_mut().note = format!("Chapter {chapter} isn't linked");
            self.status(ui);
            return;
        }
        self.0.borrow_mut().confirmation = Some(LinkEdit {
            chapter,
            expected,
            selected: None,
        });
        self.panel(ui);
    }

    fn edit_link(&self, ui: &mut Ui, edit: LinkEdit) {
        let (media, title, total) = {
            let s = self.0.borrow();
            if s.work {
                return;
            }
            let Some(manga) = s.manga.as_ref() else {
                return;
            };
            (s.media, manga.title.clone(), manga.total)
        };
        let chapter = edit.chapter;
        let linked = edit.selected.is_some();
        self.work(ui, "Updating chapter links…", store::ordered(move || {
            let store = media.store()?;
            store.update(|collection| {
                let existing = collection.entries.get(&media.key).and_then(|m| m.chapters.get(&chapter));
                if existing != edit.expected.as_ref() { return Err("The link or saved page changed; cancel and reload links before trying again".into()); }
                if let Some((kind, path)) = &edit.selected {
                    if !collection.entries.contains_key(&media.key) { collection.register(media.key, title, total)?; }
                    collection.associate_chapter(media.key, chapter, *kind, path)?;
                } else if let Some(manga) = collection.entries.get_mut(&media.key) {
                    manga.chapters.remove(&chapter);
                }
                Ok(())
            }).map_err(|e| e.to_string())?;
            media.load()?.ok_or_else(|| "Manga disappeared from chapter store".into())
        }), move |r, ui, manga| {
            r.set_local(ui, manga, linked.then_some(chapter));
            r.0.borrow_mut().note = if linked { format!("Linked chapter {chapter}") } else { format!("Unlinked chapter {chapter}; source files were not changed") };
        });
    }

    fn reload(&self, ui: &mut Ui) {
        let (media, wanted) = {
            let s = self.0.borrow();
            (
                s.media,
                s.preferences.last_chapters.get(&s.media.key).copied(),
            )
        };
        self.work(
            ui,
            tr("refreshing_this_view"),
            store::ordered(move || media.load()),
            move |r, ui, manga| {
                if let Some(manga) = manga {
                    r.set_local(ui, manga, wanted);
                } else {
                    if let Some(manga) = r.0.borrow_mut().manga.as_mut() {
                        manga.chapters.clear();
                    }
                    r.set_active(ui, None, 0);
                    r.0.borrow_mut().source_panel = true;
                    r.panel(ui);
                }
            },
        );
    }

    fn browse_task(&self, ui: &mut Ui, request: Request) {
        let caption = request.caption();
        let retained = request.clone();
        self.work(
            ui,
            caption,
            async move { Ok(request.run().await) },
            move |r, ui, result| match result {
                Ok(browse) => {
                    r.0.borrow_mut().provider_failure = None;
                    r.browse(ui, Some(browse));
                }
                Err(error) => {
                    {
                        let mut s = r.0.borrow_mut();
                        s.note = error.clone();
                        s.provider_failure = Some((retained, error));
                    }
                    r.panel(ui);
                }
            },
        );
    }

    // Offers a retry for the last failed provider request.
    fn retry_row(&self, ui: &mut Ui) {
        if self.0.borrow().provider_failure.is_none() {
            return;
        }
        row(ui, |ui| {
            self.button(ui, "Retry", 96.0, |r, ui| {
                let request =
                    r.0.borrow()
                        .provider_failure
                        .as_ref()
                        .map(|(q, _)| q.clone());
                if let Some(request) = request {
                    r.browse_task(ui, request);
                }
            });
            self.button(ui, "Dismiss", 96.0, |r, ui| {
                r.0.borrow_mut().provider_failure = None;
                r.panel(ui);
            });
        });
    }

    fn browse(&self, ui: &mut Ui, browse: Option<Browse>) {
        let mut s = self.0.borrow_mut();
        if s.work {
            return;
        }
        s.browse = browse;
        drop(s);
        self.panel(ui);
    }

    fn provider_panel(&self, ui: &mut Ui, browse: Browse) {
        heading(ui, tr("read_online_manga"));
        self.retry_row(ui);
        row(ui, |ui| {
            self.button(ui, tr("local_chapter_setup"), 119.0, |r, ui| {
                r.browse(ui, None)
            });
            self.button(ui, tr("online_reader_pick_provider"), 96.0, |r, ui| {
                r.browse_task(ui, Request::Providers)
            });
            let release = match &self.0.borrow().active {
                Some(Active::Online(release)) => release.browse_back.as_deref().cloned(),
                _ => None,
            };
            if let Some(release) = release {
                self.button(ui, "Current releases", 138.0, move |r, ui| {
                    r.browse(ui, Some(release.clone()))
                });
            }
        });
        match browse {
            Browse::Providers(providers) => {
                if providers.is_empty() {
                    label(ui, "No verified manga providers are installed.");
                } else {
                    self.choice(
                        ui,
                        tr("online_reader_pick_provider"),
                        providers,
                        |r, ui, provider| r.browse(ui, Some(Browse::Search(provider))),
                    );
                }
            }
            Browse::Search(provider) => {
                let filter = if provider_preferences::all_ages_only() {
                    "all ages"
                } else {
                    "all ages and teen"
                };
                label(ui, &format!("Search {} · {filter}", provider.label));
                row(ui, |ui| {
                    let title = self
                        .0
                        .borrow()
                        .manga
                        .as_ref()
                        .map(|m| m.title.clone())
                        .unwrap_or_default();
                    let r = self.clone();
                    let p = provider.clone();
                    let input = theme::input(240.0)
                        .placeholder(tr("online_reader_search_hint"))
                        .on_submit(move |ui, query| r.search(ui, p.clone(), query))
                        .build(ui);
                    input.set_text(ui, &title);
                    self.button(ui, tr("search"), 82.0, move |r, ui| {
                        r.search(ui, provider.clone(), &input.text())
                    });
                });
            }
            Browse::Titles { provider, titles } => {
                let p = provider.clone();
                self.button(ui, tr("search"), 108.0, move |r, ui| {
                    r.browse(ui, Some(Browse::Search(p.clone())))
                });
                if titles.is_empty() {
                    label(ui, tr("online_reader_no_titles"));
                } else {
                    self.choice(
                        ui,
                        tr("online_reader_pick_title"),
                        titles,
                        move |r, ui, title| {
                            r.browse_task(ui, Request::Releases(provider.clone(), title))
                        },
                    );
                }
            }
            Browse::Chapters {
                provider,
                title,
                chapters,
            } => {
                label(ui, &title.label);
                if chapters.is_empty() {
                    label(ui, tr("online_reader_no_chapters"));
                } else {
                    let list = chapters.clone();
                    self.choice(
                        ui,
                        tr("online_reader_pick_chapter"),
                        chapters,
                        move |r, ui, chapter| {
                            r.browse_task(
                                ui,
                                Request::Resolve(
                                    provider.clone(),
                                    title.clone(),
                                    list.clone(),
                                    chapter,
                                ),
                            );
                        },
                    );
                }
            }
            Browse::Approve(release) => {
                label(
                    ui,
                    &format!(
                        "{} · {} · {} pages",
                        release.target.title,
                        release.label,
                        release.pages.len()
                    ),
                );
                let hosts = release
                    .pages
                    .hosts()
                    .iter()
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(", ");
                super::catalog::wrapped(ui, &format!("Allow page image requests to: {hosts}"));
                row(ui, |ui| {
                    let back = release.browse_back.as_deref().cloned();
                    self.button(ui, "Allow and read", 132.0, move |r, ui| {
                        r.approve(ui, release.clone())
                    });
                    self.button(ui, tr("cancel"), 80.0, move |r, ui| {
                        r.browse(ui, back.clone())
                    });
                });
            }
        }
    }

    fn choice(
        &self,
        ui: &mut Ui,
        placeholder: &str,
        choices: Arc<[Choice]>,
        apply: impl Fn(&Self, &mut Ui, Choice) + 'static,
    ) {
        let reader = Rc::downgrade(&self.0);
        let dropdown = theme::dropdown(choices.iter().map(|choice| &choice.label).cloned(), 290.0)
            .placeholder(placeholder)
            .on_change(move |ui, i| {
                if let (Some(r), Some(choice)) = (reader.upgrade(), choices.get(i)) {
                    let reader = Self(r);
                    reader.reset_source_choice(ui);
                    apply(&reader, ui, choice.clone());
                }
            })
            .build(ui);
        self.0.borrow().transients.borrow_mut().sources = Some(dropdown);
    }

    fn reset_source_choice(&self, ui: &mut Ui) {
        let state = self.0.borrow();
        if let Some(dropdown) = &state.transients.borrow().sources {
            dropdown.set_selected(ui, None);
        }
    }

    fn search(&self, ui: &mut Ui, provider: Choice, query: &str) {
        let query = query.trim();
        if query.is_empty() || query.chars().count() > 256 || query.chars().any(char::is_control) {
            self.0.borrow_mut().note = "Enter a title of 1–256 characters".into();
            self.status(ui);
            return;
        }
        self.browse_task(
            ui,
            Request::Search(
                provider,
                query.into(),
                provider_preferences::all_ages_only(),
            ),
        );
    }

    fn approve(&self, ui: &mut Ui, release: Release) {
        let page = {
            let mut s = self.0.borrow_mut();
            if s.work {
                return;
            }
            s.browse = release.browse_back.as_deref().cloned();
            s.preferences
                .online_positions
                .get(&release.key)
                .copied()
                .unwrap_or(0)
                .min(release.pages.len() - 1)
        };
        self.set_active(ui, Some(Active::Online(release)), page);
    }
}

impl State {
    fn record(&mut self, page: usize) -> Option<Save> {
        match self.active.as_ref()? {
            Active::Local { chapter, source } => {
                if let Some(entry) = self
                    .manga
                    .as_mut()
                    .and_then(|m| m.chapters.get_mut(chapter))
                {
                    entry.page = page;
                }
                self.preferences
                    .last_chapters
                    .insert(self.media.key, *chapter);
                Some(Save::Local {
                    chapter: *chapter,
                    source: source.clone(),
                    page,
                    remember: true,
                })
            }
            Active::Online(release) => {
                self.preferences
                    .online_positions
                    .insert(release.key.clone(), page);
                self.preferences
                    .online_resume
                    .insert(self.media.key, release.target.clone());
                Some(Save::Online {
                    key: release.key.clone(),
                    target: release.target.clone(),
                    page,
                    remember: true,
                })
            }
        }
    }
}
