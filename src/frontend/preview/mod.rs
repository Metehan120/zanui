//! Peek state. The parent owns navigation and the shared image frame.

use crate::frontend::i18n::tr;
#[cfg(test)]
mod pointer_tests;
#[cfg(test)]
mod tests;
mod view;

use std::sync::{Arc, mpsc};

use eframe::egui;
use tokio::{runtime::Runtime, task::JoinHandle};
use zanui::backend::{
    anilist,
    cache::{AnimePage, StudioLink},
    community,
};

use super::{detail::ArtworkImage, request_timeout};

#[derive(Clone)]
pub(super) enum Target {
    Anime(Arc<AnimePage>),
    Character(Arc<community::Character>),
    Cast {
        media_id: u32,
        title: String,
        entries: Arc<Vec<community::Character>>,
        page: u32,
        has_next_page: bool,
    },
    Staff {
        media_id: u32,
        entries: Arc<Vec<community::Staff>>,
    },
}

pub(super) enum Outcome {
    FullPage(Target),
    SaveArtwork(ArtworkImage),
}

/// Only navigation actions opt in; ordinary controls remain primary-click only.
pub(in crate::frontend) trait NavigationResponse {
    fn navigation_clicked(&self) -> bool;
}

impl NavigationResponse for egui::Response {
    fn navigation_clicked(&self) -> bool {
        self.clicked() || self.clicked_by(egui::PointerButton::Middle)
    }
}

pub(super) fn click(ctx: &egui::Context) -> bool {
    ctx.input(|input| {
        ((input.modifiers.alt || input.modifiers.shift) && input.pointer.primary_clicked())
            || input.pointer.button_clicked(egui::PointerButton::Middle)
    })
}

fn request_id() -> egui::Id {
    egui::Id::unique("peek-preview-request")
}

/// Last request wins; callers must intercept the normal click navigation too.
pub(super) fn queue(ctx: &egui::Context, target: Target) {
    ctx.data_mut(|data| data.insert_temp(request_id(), target));
    ctx.request_repaint();
}

pub(super) fn take_request(ctx: &egui::Context) -> Option<Target> {
    ctx.data_mut(|data| {
        let target = data.get_temp::<Target>(request_id());
        data.remove::<Target>(request_id());
        target
    })
}

fn studio_request_id() -> egui::Id {
    egui::Id::unique("peek-preview-studio-request")
}

fn queue_studio_request(ctx: &egui::Context, studio: StudioLink) {
    ctx.data_mut(|data| data.insert_temp(studio_request_id(), studio));
    ctx.request_repaint();
}

pub(super) fn take_studio_request(ctx: &egui::Context) -> Option<StudioLink> {
    ctx.data_mut(|data| {
        let studio = data.get_temp::<StudioLink>(studio_request_id());
        data.remove::<StudioLink>(studio_request_id());
        studio
    })
}

struct Message {
    generation: u64,
    finished: bool,
    result: Result<Target, String>,
}

struct RelationMessage {
    generation: u64,
    include_adult: bool,
    index: usize,
    finished: bool,
    result: Result<Vec<AnimePage>, String>,
}

#[derive(Default)]
struct RelationState {
    items: Vec<AnimePage>,
    loading: bool,
    error: Option<String>,
}

pub(super) struct Preview {
    runtime: Arc<Runtime>,
    relation_sender: mpsc::Sender<RelationMessage>,
    relation_receiver: mpsc::Receiver<RelationMessage>,
    relation_tasks: Vec<JoinHandle<()>>,
    relation_key: Option<(usize, bool)>,
    relation_generation: u64,
    relations: [RelationState; 2],
    pending_errors: Vec<(&'static str, String)>,
    sender: mpsc::Sender<Message>,
    receiver: mpsc::Receiver<Message>,
    generation: u64,
    task: Option<JoinHandle<()>>,
    target: Option<Target>,
    artwork: Option<ArtworkImage>,
    history: Vec<Target>,
    loading: bool,
    error: Option<String>,
    show_spoilers: bool,
    reset_scroll: bool,
    editor_open: bool,
    markdown: egui_commonmark::CommonMarkCache,
    prepared_description: Option<(String, bool, bool, String)>,
}

impl Preview {
    pub(super) fn new(runtime: Arc<Runtime>) -> Self {
        let (sender, receiver) = mpsc::channel();
        let (relation_sender, relation_receiver) = mpsc::channel();
        Self {
            runtime,
            relation_sender,
            relation_receiver,
            relation_tasks: Vec::new(),
            relation_key: None,
            relation_generation: 0,
            relations: Default::default(),
            pending_errors: Vec::new(),
            sender,
            receiver,
            generation: 0,
            task: None,
            target: None,
            artwork: None,
            history: Vec::new(),
            loading: false,
            error: None,
            show_spoilers: false,
            reset_scroll: false,
            editor_open: false,
            markdown: egui_commonmark::CommonMarkCache::default(),
            prepared_description: None,
        }
    }

    pub(super) fn is_open(&self) -> bool {
        self.target.is_some()
    }

    pub(super) fn open(&mut self, ctx: &egui::Context, target: Target) {
        self.history.clear();
        self.load(ctx, target);
    }

    fn navigate(&mut self, ctx: &egui::Context, target: Target) {
        if let Some(previous) = self.target.clone() {
            self.history.push(previous);
        }
        self.load(ctx, target);
    }

    fn back(&mut self, ctx: &egui::Context) {
        if let Some(target) = self.history.pop() {
            self.load(ctx, target);
        }
    }

    fn load(&mut self, ctx: &egui::Context, target: Target) {
        self.load_with_entrance(ctx, target, true);
    }

    fn load_with_entrance(&mut self, ctx: &egui::Context, target: Target, entrance: bool) {
        self.cancel();
        self.target = Some(target.clone());
        self.artwork = None;
        self.loading = true;
        self.error = None;
        self.show_spoilers = false;
        self.reset_scroll = entrance;
        self.prepared_description = None;
        self.markdown = egui_commonmark::CommonMarkCache::default();
        let generation = self.generation;
        if entrance {
            // Seed a fresh animation independently of the modal's sizing pass.
            ctx.animate_bool_with_time(animation_id(), false, 0.0);
        }
        ctx.request_repaint();
        let sender = self.sender.clone();
        let ctx = ctx.clone();
        self.task = Some(self.runtime.spawn(async move {
            let result = request_timeout::run(async {
                match target {
                    Target::Cast {
                        media_id,
                        title,
                        entries,
                        page,
                        ..
                    } => {
                        let merge = |cast: community::CharacterPage| {
                            let mut items = entries.as_ref().clone();
                            for character in cast.items {
                                if !items.iter().any(|item| item.id == character.id) {
                                    items.push(character);
                                }
                            }
                            Target::Cast {
                                media_id,
                                title: title.clone(),
                                entries: Arc::new(items),
                                page,
                                has_next_page: cast.has_next_page,
                            }
                        };
                        if let Some(cached) =
                            community::cached_media_characters(media_id, page).await
                        {
                            let _ = sender.send(Message {
                                generation,
                                finished: false,
                                result: Ok(merge(cached)),
                            });
                            ctx.request_repaint();
                        }
                        community::media_characters(media_id, page).await.map(merge)
                    }
                    Target::Staff { media_id, .. } => {
                        community::media_staff(media_id)
                            .await
                            .map(|entries| Target::Staff {
                                media_id,
                                entries: Arc::new(entries),
                            })
                    }
                    Target::Anime(page) => {
                        let id = u32::try_from(page.id)
                            .ok()
                            .filter(|id| *id > 0)
                            .ok_or_else(|| tr!(invalid_anime_id).to_owned())?;
                        if let Some(cached) = anilist::ANILIST_CLIENT.cached_media_by_id(id).await {
                            let _ = sender.send(Message {
                                generation,
                                finished: false,
                                result: Ok(Target::Anime(Arc::new(cached))),
                            });
                            ctx.request_repaint();
                        }
                        anilist::ANILIST_CLIENT
                            .get_media_by_id(id)
                            .await
                            .map(|page| Target::Anime(Arc::new(page)))
                            .map_err(|error| error.to_string())
                    }
                    Target::Character(character) => {
                        if character.id == 0 {
                            return Err(tr!(invalid_character_id).to_owned());
                        }
                        if let Some(cached) = community::cached_character(character.id).await {
                            let _ = sender.send(Message {
                                generation,
                                finished: false,
                                result: Ok(Target::Character(Arc::new(cached))),
                            });
                            ctx.request_repaint();
                        }
                        community::character(character.id)
                            .await
                            .map(|character| Target::Character(Arc::new(character)))
                    }
                }
            })
            .await;
            let _ = sender.send(Message {
                generation,
                finished: true,
                result,
            });
            ctx.request_repaint();
        }));
    }

    pub(super) fn close(&mut self, ctx: &egui::Context) {
        self.cancel();
        self.target = None;
        self.artwork = None;
        self.history.clear();
        self.loading = false;
        self.error = None;
        self.show_spoilers = false;
        self.prepared_description = None;
        self.markdown = egui_commonmark::CommonMarkCache::default();
        // A cache refresh/close must not reopen an already queued peek.
        let _ = take_request(ctx);
        ctx.request_repaint();
    }

    /// Call before parent shortcuts, not just after Modal::show: egui's first
    /// sizing pass may not yet consider this the top modal.
    pub(super) fn set_editor_open(&mut self, ctx: &egui::Context, open: bool) {
        // An outside press dismisses the editor; its release still belongs to
        // that gesture, not to the preview backdrop underneath it.
        self.editor_open = open
            || (self.editor_open
                && ctx.input(|input| input.pointer.any_down() || input.pointer.any_released()));
    }

    pub fn handle_escape(&mut self, ctx: &egui::Context) -> bool {
        if self.editor_open {
            return ctx.input(|input| input.key_pressed(egui::Key::Escape));
        }
        if !self.is_open() {
            return false;
        }
        if self.artwork.is_some() || egui::Popup::is_any_open(ctx) {
            // Let the topmost artwork modal or popup consume Escape.
            return ctx.input(|input| input.key_pressed(egui::Key::Escape));
        }
        if ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
            self.close(ctx);
            return true;
        }
        false
    }

    pub(super) fn poll(&mut self, ctx: &egui::Context) -> Vec<(&'static str, String)> {
        while let Ok(message) = self.receiver.try_recv() {
            if message.generation != self.generation || !self.is_open() {
                continue;
            }
            if message.finished {
                self.loading = false;
                self.task = None;
            }
            match message.result {
                Ok(target) => {
                    if matches!(&target, Target::Anime(page) if page.is_adult == Some(true)) {
                        self.artwork = None;
                    }
                    self.target = Some(target);
                }
                Err(error) => {
                    self.pending_errors
                        .push((tr!(preview_failed), error.clone()));
                    self.error = Some(error);
                }
            }
            ctx.request_repaint();
        }
        std::mem::take(&mut self.pending_errors)
    }

    fn clear_relations(&mut self) {
        self.relation_generation = self.relation_generation.wrapping_add(1);
        for task in self.relation_tasks.drain(..) {
            task.abort();
        }
        self.relation_key = None;
        self.relations = Default::default();
        while self.relation_receiver.try_recv().is_ok() {}
    }

    fn ensure_relations(&mut self, ctx: &egui::Context, source: usize) {
        let include_adult = ctx.data(|data| {
            data.get_temp::<bool>(egui::Id::unique("preview-include-adult"))
                .unwrap_or(false)
        });
        if self.relation_key == Some((source, include_adult)) {
            self.poll_relations(ctx);
            return;
        }
        self.clear_relations();
        self.relation_key = Some((source, include_adult));
        let Ok(id) = u32::try_from(source) else {
            return;
        };
        if id == 0 {
            return;
        }
        for (index, kind) in [
            anilist::RelationKind::Prequel,
            anilist::RelationKind::Sequel,
        ]
        .into_iter()
        .enumerate()
        {
            self.relations[index].loading = true;
            let sender = self.relation_sender.clone();
            let ctx = ctx.clone();
            let generation = self.relation_generation;
            self.relation_tasks.push(self.runtime.spawn(async move {
                let result = request_timeout::run(async {
                    if let Some(cached) = anilist::ANILIST_CLIENT
                        .cached_related_anime(id, kind, include_adult)
                        .await
                    {
                        let _ = sender.send(RelationMessage {
                            generation,
                            include_adult,
                            index,
                            finished: false,
                            result: Ok(cached.items),
                        });
                        ctx.request_repaint();
                    }
                    anilist::related_anime(id, kind, include_adult)
                        .await
                        .map(|page| page.items)
                        .map_err(|error| error.to_string())
                })
                .await;
                let _ = sender.send(RelationMessage {
                    generation,
                    include_adult,
                    index,
                    finished: true,
                    result,
                });
                ctx.request_repaint();
            }));
        }
    }

    fn poll_relations(&mut self, ctx: &egui::Context) {
        while let Ok(message) = self.relation_receiver.try_recv() {
            if message.generation != self.relation_generation
                || self.relation_key.map(|key| key.1) != Some(message.include_adult)
                || !matches!(self.target, Some(Target::Anime(_)))
            {
                continue;
            }
            let state = &mut self.relations[message.index];
            if message.finished {
                state.loading = false;
            }
            match message.result {
                Ok(items) => {
                    state.items = items
                        .into_iter()
                        .filter(|page| {
                            page.id > 0
                                && Some(page.id) != self.relation_key.map(|key| key.0)
                                && (message.include_adult || page.is_adult == Some(false))
                        })
                        .collect()
                }
                Err(error) => {
                    self.pending_errors
                        .push((tr!(preview_relations_failed), error.clone()));
                    state.error = Some(error);
                }
            }
            ctx.request_repaint();
        }
    }

    fn cancel(&mut self) {
        self.clear_relations();
        self.generation = self.generation.wrapping_add(1);
        if let Some(task) = self.task.take() {
            task.abort();
        }
        while self.receiver.try_recv().is_ok() {}
    }
}

impl Drop for Preview {
    fn drop(&mut self) {
        self.cancel();
    }
}

fn animation_id() -> egui::Id {
    egui::Id::unique("peek-preview-entrance")
}
