use std::io::Cursor;

use egui::{Color32, Rect, Sense, epaint::Shape, pos2};
use zanui::backend::cache::storage::{CACHE_TTL, now};

use super::{
    decode::{MAX_EDGE, decode, decode_with_permit, upload_target},
    paint::crop_uv,
    request::{refresh_deadline, run_image_request},
    residency::ERROR_NOTICE_INTERVAL,
    *,
};
use crate::frontend::{BORDER, MUTED, SURFACE};

fn animation_frame(
    ctx: &egui::Context,
    time: f64,
    paint: impl FnMut(&egui::Context),
) -> egui::FullOutput {
    crate::frontend::tests::run_pass(
        ctx,
        egui::RawInput {
            time: Some(time),
            screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), Vec2::splat(500.0))),
            ..Default::default()
        },
        paint,
    )
}

fn complete_texture(images: &Images, target: u32) {
    images
        .sender
        .try_send(LoadedImage {
            key: "animated".into(),
            result: Ok((
                Some(egui::ColorImage::filled([4, 2], Color32::WHITE)),
                Instant::now() + CACHE_TTL,
            )),
            finished: true,
            completed_at: Instant::now(),
            request_id: 0,
            target,
            source_edge: 1024,
        })
        .unwrap();
}

fn textured_alphas(output: &egui::FullOutput, id: egui::TextureId) -> Vec<u8> {
    output
        .shapes
        .iter()
        .filter_map(|shape| match &shape.shape {
            Shape::Rect(rect)
                if rect
                    .brush
                    .as_ref()
                    .is_some_and(|brush| brush.fill_texture_id == id) =>
            {
                Some(rect.fill.a())
            }
            Shape::Mesh(mesh) if mesh.texture_id == id => {
                mesh.vertices.first().map(|vertex| vertex.color.a())
            }
            _ => None,
        })
        .collect()
}

#[test]
fn reduced_motion_finishes_an_in_flight_artwork_fade() {
    let ctx = egui::Context::default();
    let mut entry = Entry {
        fade_started: Some(1.0),
        ..Default::default()
    };
    animation_frame(&ctx, 1.01, |ctx| {
        assert!(entry.texture_opacity(ctx) < 1.0);
    });
    ctx.data_mut(|data| data.insert_temp(egui::Id::unique("zanui-reduced-motion"), true));
    let mut output = None;
    for time in [1.02, 1.03, 1.04, 1.05] {
        output = Some(animation_frame(&ctx, time, |ctx| {
            assert_eq!(entry.texture_opacity(ctx), 1.0);
            assert!(entry.fade_started.is_none());
        }));
    }
    assert!(
        !output.unwrap().viewport_output[&egui::ViewportId::ROOT]
            .repaint_delay
            .is_zero()
    );
    ctx.data_mut(|data| data.insert_temp(egui::Id::unique("zanui-reduced-motion"), false));
    animation_frame(&ctx, 1.06, |ctx| {
        assert_eq!(entry.texture_opacity(ctx), 1.0)
    });
}

#[test]
fn first_texture_fades_without_restarting_on_upgrade_or_refresh() {
    let mut images = Images::new(Arc::new(Runtime::new().unwrap()));
    images.set_paused(true);
    images.entries.insert("animated".into(), Entry::default());
    let ctx = egui::Context::default();
    let source = ImageType::ImageUrl("animated".into());
    complete_texture(&images, 128);
    for (time, replacement, expected_alpha) in [
        (1.0, false, 0),
        (1.045, false, 40),
        (1.09, true, 128), // Resize upgrade during the original fade.
        (1.2, false, 255),
        (1.3, true, 255), // Successful refresh of visible artwork.
    ] {
        if replacement {
            complete_texture(&images, 512);
        }
        let output = animation_frame(&ctx, time, |ctx| {
            images.poll(ctx);
            ctx.root_ui(|ui| {
                let response =
                    images.paint_with_radius_zoomed(ui, &source, Vec2::new(120.0, 180.0), "", 10);
                assert_eq!(response.rect.size(), Vec2::new(120.0, 180.0));
                assert_eq!(response.sense, Sense::hover());
            });
        });
        let entry = &images.entries["animated"];
        let alphas = textured_alphas(&output, entry.texture.as_ref().unwrap().id());
        // egui may omit a fully transparent image.
        if expected_alpha != 0 {
            assert_eq!(alphas, vec![expected_alpha]);
        } else {
            assert!(alphas.iter().all(|alpha| *alpha == 0));
        }
        assert_eq!(entry.fade_started.is_some(), time < 1.18);
    }
}

#[test]
fn ambient_fade_scales_plain_and_frosted_tints_and_expires_offscreen() {
    for frosted in [false, true] {
        let mut images = Images::new(Arc::new(Runtime::new().unwrap()));
        images.entries.insert("animated".into(), Entry::default());
        let ctx = egui::Context::default();
        let source = ImageType::ImageUrl("animated".into());
        complete_texture(&images, 1024);
        animation_frame(&ctx, 1.0, |ctx| images.poll(ctx));
        for (time, expected_alpha) in [
            (1.09, if frosted { 12 } else { 100 }),
            (2.0, if frosted { 24 } else { 200 }),
        ] {
            let output = animation_frame(&ctx, time, |ctx| {
                ctx.root_ui(|ui| {
                    images.paint_ambient(
                        ui,
                        &source,
                        Rect::from_min_size(pos2(20.0, 20.0), Vec2::splat(200.0)),
                        frosted,
                        200,
                    );
                });
            });
            let entry = &images.entries["animated"];
            assert_eq!(
                textured_alphas(&output, entry.texture.as_ref().unwrap().id()),
                vec![expected_alpha; if frosted { 9 } else { 1 }]
            );
            assert_eq!(entry.fade_started.is_some(), time < 1.18);
        }
    }
}

#[test]
fn fade_repaints_only_while_visible_and_active() {
    for (visible, start_time, active) in
        [(true, 1.01, true), (false, 1.01, false), (true, 2.0, false)]
    {
        let ctx = egui::Context::default();
        let mut images = Images::new(Arc::new(Runtime::new().unwrap()));
        images.set_paused(true);
        images.entries.insert("animated".into(), Entry::default());
        complete_texture(&images, 128);
        animation_frame(&ctx, 1.0, |ctx| images.poll(ctx));
        let mut last_output = None;
        for step in 0..4 {
            last_output = Some(animation_frame(
                &ctx,
                start_time + step as f64 * 0.01,
                |ctx| {
                    ctx.root_ui(|ui| {
                        if !visible {
                            ui.set_clip_rect(Rect::NOTHING);
                        }
                        images.paint(
                            ui,
                            &ImageType::ImageUrl("animated".into()),
                            Vec2::splat(180.0),
                            "",
                        );
                    });
                },
            ));
        }
        assert_eq!(
            last_output.unwrap().viewport_output[&egui::ViewportId::ROOT]
                .repaint_delay
                .is_zero(),
            active
        );
        assert!(images.tasks.is_empty());
    }
}

#[test]
fn shimmer_only_animates_visible_pending_placeholders() {
    let runtime = Arc::new(Runtime::new().unwrap());
    for (loading, resident, visible, reduced) in [
        (true, false, true, false),
        (false, false, true, false),
        (true, true, true, false),
        (true, false, false, false),
        (true, false, true, true),
    ] {
        let ctx = egui::Context::default();
        ctx.data_mut(|data| data.insert_temp(egui::Id::unique("zanui-reduced-motion"), reduced));
        let mut images = Images::new(runtime.clone());
        images.set_paused(true);
        images.entries.insert(
            "animated".into(),
            Entry {
                loading,
                texture: resident.then(|| {
                    ctx.load_texture(
                        "resident",
                        egui::ColorImage::filled([2, 2], Color32::WHITE),
                        Default::default(),
                    )
                }),
                ..Default::default()
            },
        );
        let mut last_output = None;
        for time in [1.0, 1.1, 1.2, 1.3] {
            last_output = Some(animation_frame(&ctx, time, |ctx| {
                ctx.root_ui(|ui| {
                    if !visible {
                        ui.set_clip_rect(Rect::NOTHING);
                    }
                    images.paint(
                        ui,
                        &ImageType::ImageUrl("animated".into()),
                        Vec2::splat(180.0),
                        "",
                    );
                });
            }));
        }
        let output = last_output.unwrap();
        let shimmer = loading && !resident && visible && !reduced;
        assert_eq!(output.shapes.iter().any(|shape| matches!(&shape.shape, Shape::Mesh(mesh) if mesh.texture_id == egui::TextureId::default())), shimmer);
        assert_eq!(
            output.viewport_output[&egui::ViewportId::ROOT]
                .repaint_delay
                .is_zero(),
            shimmer
        );
        assert!(images.tasks.is_empty());
    }
}

#[test]
fn ambient_startup_request_survives_until_its_first_texture_arrives() {
    // Keep the runtime undriven: simulate completion without network access.
    let runtime = Arc::new(
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap(),
    );
    let mut images = Images::new(runtime);
    let ctx = egui::Context::default();
    let source = ImageType::ImageUrl("https://example.invalid/banner.jpg".into());
    let key = "https://example.invalid/banner.jpg";
    crate::frontend::tests::run_pass(&ctx, egui::RawInput::default(), |ctx| {
        images.request_ambient(ctx, &source);
        images.finish_frame(ctx);
        assert!(images.entries[key].loading);
        assert!(images.tasks.contains_key(key));
    });
    let request_id = images.entries[key].request_id;
    images
        .sender
        .try_send(LoadedImage {
            key: key.into(),
            result: Ok((
                Some(egui::ColorImage::filled([4, 2], Color32::WHITE)),
                Instant::now() + CACHE_TTL,
            )),
            finished: true,
            completed_at: Instant::now(),
            request_id,
            target: 1024,
            source_edge: 4,
        })
        .unwrap();
    let output = crate::frontend::tests::run_pass(&ctx, egui::RawInput::default(), |ctx| {
        images.poll(ctx);
        ctx.root_ui(|ui| {
            images.request_ambient(ctx, &source);
            images.paint_ambient(ui, &source, ui.available_rect_before_wrap(), false, 255);
        });
        images.finish_frame(ctx);
    });
    let entry = &images.entries[key];
    let texture_id = entry.texture.as_ref().unwrap().id();
    assert!(!entry.loading);
    assert!(!entry.unpainted_upload);
    assert!(
        output.shapes.iter().any(|shape| match &shape.shape {
            Shape::Mesh(mesh) => mesh.texture_id == texture_id,
            Shape::Rect(rect) => rect
                .brush
                .as_ref()
                .is_some_and(|brush| brush.fill_texture_id == texture_id),
            _ => false,
        }),
        "completed ambient artwork must be painted without navigation or refresh"
    );
}

#[test]
fn detail_refresh_restores_ambient_with_foreground_artwork_scrolled_away() {
    use crate::frontend::{Detail, Message, View, Zanui};
    use zanui::backend::cache::AnimePage;

    // Never drive the runtime: requests and completions are entirely offline.
    let runtime = Arc::new(
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap(),
    );
    for banner in [false, true] {
        let mut app = Zanui::empty(runtime.clone());
        app.workspace.ready = true;
        app.view = View::Detail;
        let page = Arc::new(AnimePage {
            id: 42,
            title: "Ambient regression".into(),
            image: ImageType::ImageUrl("cover".into()),
            banner: banner.then(|| ImageType::ImageUrl("banner".into())),
            description: "Long story paragraph.\n\n".repeat(500),
            ..Default::default()
        });
        app.detail = Some(Detail {
            page: page.clone(),
            refreshed_at: Some(Instant::now()),
            generation: 0,
            loading: false,
            error: None,
            task: None,
        });
        let ctx = egui::Context::default();
        crate::frontend::configure_style(&ctx);
        let render = |app: &mut Zanui, time, scroll| {
            crate::frontend::tests::run_pass(
                &ctx,
                egui::RawInput {
                    time: Some(time),
                    screen_rect: Some(Rect::from_min_size(
                        pos2(0.0, 0.0),
                        Vec2::new(1200.0, 800.0),
                    )),
                    events: if scroll {
                        vec![
                            egui::Event::PointerMoved(pos2(900.0, 650.0)),
                            egui::Event::MouseWheel {
                                unit: egui::MouseWheelUnit::Point,
                                delta: Vec2::new(0.0, -800.0),
                                phase: egui::TouchPhase::Move,
                                source: egui::MouseWheelSource::Unknown,
                                modifiers: egui::Modifiers::NONE,
                            },
                        ]
                    } else {
                        vec![]
                    },
                    ..Default::default()
                },
                |ctx| {
                    app.images.poll(ctx);
                    ctx.root_ui(|ui| app.draw(ui));
                },
            )
        };
        render(&mut app, 1.0, false);
        for step in 0..8 {
            render(&mut app, 2.0 + step as f64, true);
        }
        let key = if banner { "banner" } else { "cover" };
        // A fresh foreground-only cover would not be requested at this offset.
        app.images.clear();
        render(&mut app, 11.0, false);
        assert!(app.images.entries[key].loading);
        if banner {
            assert!(!app.images.entries.contains_key("cover"));
        }
        app.refresh_anime_cache(&ctx);
        let generation = app.detail.as_ref().unwrap().generation;
        app.detail.as_mut().unwrap().task.take().unwrap().abort();
        app.accept(Message::AnimeRefreshed {
            generation,
            result: Ok((*page).clone()),
        });
        assert!(!app.images.entries.contains_key(key));
        for time in [12.0, 13.0] {
            render(&mut app, time, false);
            assert!(app.images.entries[key].loading);
            assert!(app.images.tasks.contains_key(key));
        }
        let request_id = app.images.entries[key].request_id;
        app.images
            .sender
            .try_send(LoadedImage {
                key: key.into(),
                result: Ok((
                    Some(egui::ColorImage::filled([4, 2], Color32::WHITE)),
                    Instant::now() + CACHE_TTL,
                )),
                finished: true,
                completed_at: Instant::now(),
                request_id,
                target: MAX_EDGE,
                source_edge: 4,
            })
            .unwrap();
        render(&mut app, 14.0, false);
        let output = render(&mut app, 15.0, false);
        let entry = &app.images.entries[key];
        assert!(!entry.loading);
        assert!(!entry.unpainted_upload);
        assert_eq!(
            textured_alphas(&output, entry.texture.as_ref().unwrap().id()),
            vec![105]
        );
        if banner {
            assert!(!app.images.entries.contains_key("cover"));
        }
    }
}

#[test]
fn ambient_reload_rejects_late_results_after_invalidation_and_clear() {
    let runtime = Arc::new(
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap(),
    );
    let mut images = Images::new(runtime);
    let ctx = egui::Context::default();
    let source = ImageType::ImageUrl("ambient".into());
    let key = "ambient";
    for clear in [false, true] {
        images.request_ambient(&ctx, &source);
        let old_id = images.entries[key].request_id;
        let old_sender = images.sender.clone();
        if clear {
            images.clear();
        } else {
            images.invalidate(&source);
        }
        images.request_ambient(&ctx, &source);
        let new_id = images.entries[key].request_id;
        assert_ne!(old_id, new_id);
        let completion = |request_id| LoadedImage {
            key: key.into(),
            result: Ok((
                Some(egui::ColorImage::filled([4, 2], Color32::WHITE)),
                Instant::now() + CACHE_TTL,
            )),
            finished: true,
            completed_at: Instant::now(),
            request_id,
            target: MAX_EDGE,
            source_edge: 4,
        };
        let late = old_sender.try_send(completion(old_id));
        assert_eq!(late.is_err(), clear);
        images.poll(&ctx);
        let entry = &images.entries[key];
        assert_eq!(entry.request_id, new_id);
        assert!(entry.loading);
        assert!(entry.texture.is_none());
        assert!(images.tasks.contains_key(key));
        images.sender.try_send(completion(new_id)).unwrap();
        images.poll(&ctx);
        assert!(images.entries[key].texture.is_some());
        images.clear();
    }
}

#[test]
fn targeted_invalidation_keeps_other_artwork_and_retires_painted_texture() {
    let runtime = Arc::new(Runtime::new().unwrap());
    let mut images = Images::new(runtime);
    let ctx = egui::Context::default();
    let texture = ctx.load_texture(
        "target",
        egui::ColorImage::filled([2, 2], Color32::WHITE),
        Default::default(),
    );
    images.entries.insert(
        "target".into(),
        Entry {
            texture: Some(texture),
            last_visible: Some(7),
            ..Default::default()
        },
    );
    images.entries.insert("unrelated".into(), Entry::default());
    images.invalidate(&ImageType::CachedImage("target".into()));
    assert!(!images.entries.contains_key("target"));
    assert!(images.entries.contains_key("unrelated"));
    assert_eq!(images.retired.len(), 1);
    assert_eq!(images.retired[0].0, 7);
    images.invalidate(&ImageType::Missing);
    images.invalidate(&ImageType::ImageUrl("target".into()));
    assert_eq!(images.retired.len(), 1);
}

#[test]
fn loaded_images_and_borders_share_the_requested_rounding() {
    let runtime = Arc::new(Runtime::new().unwrap());
    let mut images = Images::new(runtime);
    let ctx = egui::Context::default();
    let texture = ctx.load_texture(
        "rounded image",
        egui::ColorImage::filled([4, 2], Color32::WHITE),
        egui::TextureOptions::LINEAR,
    );
    let texture_id = texture.id();
    let texture_size = texture.resolution_vec2();
    let source = ImageType::ImageUrl("https://example.invalid/loaded.jpg".into());
    images.entries.insert(
        "https://example.invalid/loaded.jpg".into(),
        Entry {
            texture: Some(texture),
            refresh_at: Some(Instant::now() + CACHE_TTL),
            ..Entry::default()
        },
    );
    let size = Vec2::new(240.0, 80.0);
    for radius in [0_u8, 10, 24] {
        let mut allocated_rect = None;
        let output = crate::frontend::tests::run_pass(&ctx, egui::RawInput::default(), |ctx| {
            ctx.root_ui(|ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    let response = images.paint_with_radius(ui, &source, size, "Loaded", radius);
                    assert_eq!(response.sense, Sense::hover());
                    allocated_rect = Some(response.rect);
                })
            });
        });
        let rect = allocated_rect.unwrap();
        assert_eq!(rect.size(), size);
        let (image_index, image) = output
            .shapes
            .iter()
            .enumerate()
            .find_map(|(index, clipped)| match &clipped.shape {
                Shape::Rect(shape)
                    if shape
                        .brush
                        .as_ref()
                        .is_some_and(|brush| brush.fill_texture_id == texture_id) =>
                {
                    Some((index, shape))
                }
                _ => None,
            })
            .expect("loaded art must use a textured rounded rectangle");
        assert_eq!(image.rect, rect);
        assert_eq!(image.corner_radius, egui::CornerRadius::same(radius));
        assert_eq!(
            image.brush.as_ref().unwrap().uv,
            crop_uv(texture_size, size)
        );
        assert_eq!(image.fill, Color32::WHITE);
        let (border_index, border) = output
            .shapes
            .iter()
            .enumerate()
            .find_map(|(index, clipped)| match &clipped.shape {
                Shape::Rect(shape) if shape.stroke == egui::Stroke::new(1.0_f32, BORDER()) => {
                    Some((index, shape))
                }
                _ => None,
            })
            .expect("art must have a subtle outline");
        assert!(border_index > image_index);
        assert_eq!(border.rect, rect);
        assert_eq!(border.corner_radius, image.corner_radius);
        assert_eq!(border.stroke_kind, egui::StrokeKind::Inside);

        let primitives = ctx.tessellate(output.shapes, output.pixels_per_point);
        let mesh = primitives
            .iter()
            .find_map(|clipped| match &clipped.primitive {
                egui::epaint::Primitive::Mesh(mesh) if mesh.texture_id == texture_id => Some(mesh),
                _ => None,
            })
            .expect("loaded art must produce textured primitives");
        if radius > 0 {
            assert!(mesh.vertices.len() > 4);
            assert!(mesh.vertices.iter().all(|vertex| vertex.pos != rect.min));
        }
        assert!(images.tasks.is_empty());
    }
}

#[test]
fn paint_defaults_to_ten_point_corners_and_keeps_its_unit_return() {
    let mut images = Images::new(Arc::new(Runtime::new().unwrap()));
    let ctx = egui::Context::default();
    let output = crate::frontend::tests::run_pass(&ctx, egui::RawInput::default(), |ctx| {
        ctx.root_ui(|ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                let _: () = images.paint(ui, &ImageType::Missing, Vec2::splat(100.0), "");
            })
        });
    });
    let background = output
        .shapes
        .iter()
        .find_map(|clipped| match &clipped.shape {
            Shape::Rect(shape) if shape.fill == SURFACE() => Some(shape),
            _ => None,
        })
        .unwrap();
    assert_eq!(background.corner_radius, egui::CornerRadius::same(10));
    assert!(images.entries.is_empty());
    assert!(images.tasks.is_empty());
}

#[test]
fn missing_failed_and_loading_placeholders_do_not_start_unwanted_requests() {
    let runtime = Arc::new(Runtime::new().unwrap());
    let ctx = egui::Context::default();
    for (source, entry) in [
        (ImageType::Missing, None),
        (
            ImageType::ImageUrl("https://example.invalid/failed.jpg".into()),
            Some(Entry {
                error: Some("offline".into()),
                refresh_at: Some(Instant::now() + CACHE_TTL),
                ..Entry::default()
            }),
        ),
        (
            ImageType::CachedImage("https://example.invalid/loading.jpg".into()),
            Some(Entry {
                loading: true,
                refresh_at: Some(Instant::now()),
                ..Entry::default()
            }),
        ),
    ] {
        let mut images = Images::new(Arc::clone(&runtime));
        if let Some(entry) = entry {
            let url = match &source {
                ImageType::ImageUrl(url) | ImageType::CachedImage(url) => url,
                ImageType::Missing => unreachable!(),
            };
            images.entries.insert(format!("{url}"), entry);
        }
        let entry_count = images.entries.len();
        for _ in 0..3 {
            let output = crate::frontend::tests::run_pass(&ctx, egui::RawInput::default(), |ctx| {
                ctx.root_ui(|ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        let response = images.paint_with_radius(
                            ui,
                            &source,
                            Vec2::new(80.0, 120.0),
                            "Alpha Beta",
                            18,
                        );
                        assert_eq!(response.rect.size(), Vec2::new(80.0, 120.0));
                    })
                });
            });
            assert!(output.shapes.iter().any(|clipped| matches!(
                &clipped.shape,
                Shape::Rect(shape)
                    if shape.fill == SURFACE()
                        && shape.corner_radius == egui::CornerRadius::same(18)
            )));
            assert!(output.shapes.iter().any(|clipped| matches!(
                &clipped.shape,
                Shape::Text(text)
                    if text.galley.job.text == "AB"
                        && text.galley.job.sections.iter().all(|section| section.format.color == MUTED())
            )));
            assert_eq!(images.entries.len(), entry_count);
            assert!(images.tasks.is_empty());
            assert!(images.receiver.try_recv().is_err());
        }
    }
}

#[test]
fn placeholder_initials_skip_unsupported_glyphs() {
    let mut images = Images::new(Arc::new(Runtime::new().unwrap()));
    let ctx = egui::Context::default();
    let output = crate::frontend::tests::run_pass(&ctx, egui::RawInput::default(), |ctx| {
        ctx.root_ui(|ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                assert!(!ui.fonts_mut(|fonts| {
                    fonts.has_glyph(&egui::FontId::proportional(24.0), '\u{20000}')
                }));
                images.paint(
                    ui,
                    &ImageType::Missing,
                    Vec2::splat(100.0),
                    "\u{20000} Alpha",
                );
            })
        });
    });
    let initials = output
        .shapes
        .iter()
        .find_map(|clipped| match &clipped.shape {
            Shape::Text(text) => Some(text.galley.job.text.as_str()),
            _ => None,
        })
        .unwrap();
    assert_eq!(initials, "A");
    assert!(images.entries.is_empty());
    assert!(images.tasks.is_empty());
}

#[test]
fn clearing_textures_cancels_work_and_discards_late_completions() {
    let runtime = Arc::new(Runtime::new().unwrap());
    let mut images = Images::new(Arc::clone(&runtime));
    let task = runtime.spawn(std::future::pending::<()>());
    images.tasks.insert("old".into(), task.abort_handle());
    images.entries.insert("old".into(), Entry::default());
    let old_sender = images.sender.clone();
    images.clear();
    assert!(images.entries.is_empty());
    assert!(runtime.block_on(task).unwrap_err().is_cancelled());
    assert!(
        old_sender
            .try_send(LoadedImage {
                finished: true,
                request_id: 0,
                target: 128,
                source_edge: 1,
                key: "old".into(),
                result: Err("late response".into()),
                completed_at: Instant::now(),
            })
            .is_err()
    );
    images.poll(&egui::Context::default());
    assert!(images.entries.is_empty());
}

#[test]
fn offscreen_posters_do_not_start_download_or_decode_tasks() {
    let runtime = Arc::new(
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap(),
    );
    let mut images = Images::new(runtime.clone());
    let ctx = egui::Context::default();
    let _ = crate::frontend::tests::run_pass(
        &ctx,
        egui::RawInput {
            screen_rect: Some(Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(320.0, 200.0),
            )),
            ..Default::default()
        },
        |ctx| {
            ctx.root_ui(|ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    ui.add_space(500.0);
                    images.paint(
                        ui,
                        &ImageType::ImageUrl("https://example.invalid/offscreen.jpg".into()),
                        egui::vec2(160.0, 225.0),
                        "Offscreen anime",
                    );
                })
            });
        },
    );
    assert!(images.entries.is_empty());
    assert!(images.tasks.is_empty());
    assert_eq!(runtime.metrics().num_alive_tasks(), 0);
}

#[test]
fn paused_images_do_not_start_requests() {
    let runtime = Arc::new(Runtime::new().unwrap());
    let mut images = Images::new(runtime);
    images.set_paused(true);
    let ctx = egui::Context::default();
    let _ = crate::frontend::tests::run_pass(&ctx, egui::RawInput::default(), |ctx| {
        ctx.root_ui(|ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                images.paint(
                    ui,
                    &ImageType::ImageUrl("https://example.invalid/no-network.jpg".into()),
                    Vec2::splat(100.0),
                    "test",
                );
            })
        });
    });
    assert!(images.entries.is_empty());
    assert!(images.tasks.is_empty());
}

#[test]
fn ready_and_failed_entries_refresh_at_their_deadline() {
    let now = Instant::now();
    let ctx = egui::Context::default();
    let texture = ctx.load_texture(
        "test",
        egui::ColorImage::filled([1, 1], Color32::WHITE),
        egui::TextureOptions::LINEAR,
    );
    for mut entry in [
        Entry {
            texture: Some(texture),
            refresh_at: Some(refresh_deadline(1000, 1000, now)),
            ..Entry::default()
        },
        Entry {
            error: Some("failed".into()),
            refresh_at: Some(now + CACHE_TTL),
            ..Entry::default()
        },
    ] {
        assert!(!entry.needs_refresh(now));
        assert!(!entry.needs_refresh(now + CACHE_TTL - std::time::Duration::from_nanos(1)));
        assert!(entry.needs_refresh(now + CACHE_TTL));
        entry.loading = true;
        assert!(!entry.needs_refresh(now + CACHE_TTL));
    }
    assert!(Entry::default().needs_refresh(now));
}

#[test]
fn artwork_error_notices_ignore_timeouts_refreshes_and_repeated_failures() {
    let mut images = Images::new(Arc::new(Runtime::new().unwrap()));
    let ctx = egui::Context::default();
    let start = Instant::now();
    let mut fail = |key: &str, error: &str, at: Instant| {
        images.entries.insert(key.into(), Entry::default());
        images
            .sender
            .try_send(LoadedImage {
                key: key.into(),
                result: Err(error.into()),
                finished: true,
                completed_at: at,
                request_id: 0,
                target: 128,
                source_edge: 0,
            })
            .unwrap();
        images.poll(&ctx);
    };
    fail(
        "timeout",
        super::super::request_timeout::TIMEOUT_MESSAGE,
        start,
    );
    fail("first", "offline", start);
    drop(fail);
    assert!(images.take_error_notice().is_some());
    assert!(images.take_error_notice().is_none());
    images
        .sender
        .try_send(LoadedImage {
            key: "first".into(),
            result: Err("offline".into()),
            finished: true,
            completed_at: start + ERROR_NOTICE_INTERVAL,
            request_id: 0,
            target: 128,
            source_edge: 0,
        })
        .unwrap();
    images.poll(&ctx);
    assert!(images.take_error_notice().is_none());
    images.entries.insert("second".into(), Entry::default());
    images
        .sender
        .try_send(LoadedImage {
            key: "second".into(),
            result: Err("offline".into()),
            finished: true,
            completed_at: start + ERROR_NOTICE_INTERVAL,
            request_id: 0,
            target: 128,
            source_edge: 0,
        })
        .unwrap();
    images.poll(&ctx);
    assert!(images.take_error_notice().is_some());
}

#[test]
fn poll_preserves_the_texture_on_failure_and_keeps_refresh_deadlines() {
    let runtime = Arc::new(Runtime::new().unwrap());
    let mut images = Images::new(runtime);
    let ctx = egui::Context::default();
    let texture = ctx.load_texture(
        "test",
        egui::ColorImage::filled([1, 1], Color32::WHITE),
        egui::TextureOptions::LINEAR,
    );
    let original_id = texture.id();
    let key = "https://example.com/cover.jpg";
    let completed_at = Instant::now();
    images.entries.insert(
        key.into(),
        Entry {
            texture: Some(texture),
            refresh_at: Some(completed_at),
            loading: true,
            error: None,
            ..Entry::default()
        },
    );
    images
        .sender
        .try_send(LoadedImage {
            finished: true,
            request_id: 0,
            target: 128,
            source_edge: 1,
            key: key.into(),
            result: Err("offline".into()),
            completed_at,
        })
        .unwrap();
    images.poll(&ctx);
    assert!(images.take_error_notice().is_none());
    let entry = &images.entries[key];
    assert_eq!(entry.texture.as_ref().unwrap().id(), original_id);
    assert_eq!(entry.error.as_deref(), Some("offline"));
    assert_eq!(entry.refresh_at, Some(completed_at + STALE_RETRY_DELAY));
    assert!(!entry.loading);
    assert!(!entry.needs_refresh(completed_at));
    assert!(entry.needs_refresh(completed_at + STALE_RETRY_DELAY));

    let completed_at = Instant::now();
    let refresh_at = completed_at + Duration::from_secs(30);
    images
        .sender
        .try_send(LoadedImage {
            finished: true,
            request_id: 0,
            target: 128,
            source_edge: 1,
            key: key.into(),
            result: Ok((
                Some(egui::ColorImage::filled([1, 1], Color32::BLACK)),
                refresh_at,
            )),
            completed_at,
        })
        .unwrap();
    images.poll(&ctx);
    let entry = &images.entries[key];
    assert!(entry.texture.is_some());
    assert!(entry.error.is_none());
    assert_eq!(entry.refresh_at, Some(refresh_at));
    assert!(!entry.loading);
}

#[test]
fn loading_cached_bytes_preserves_age_through_decoding_and_poll() {
    let runtime = Arc::new(Runtime::new().unwrap());
    let mut images = Images::new(runtime);
    let ctx = egui::Context::default();
    let loaded_at = Instant::now();
    let unix_now = 1000;
    let fetched_at = unix_now - CACHE_TTL.as_secs() + 1;
    let refresh_at = refresh_deadline(fetched_at, unix_now, loaded_at);
    assert_eq!(refresh_at, loaded_at + Duration::from_secs(1));
    let completed_at = loaded_at + Duration::from_secs(2);
    let key = "http://example.invalid/cover.jpg";
    images.entries.insert(key.into(), Entry::default());
    images
        .sender
        .try_send(LoadedImage {
            finished: true,
            request_id: 0,
            target: 128,
            source_edge: 1,
            key: key.into(),
            result: Ok((
                Some(egui::ColorImage::filled([1, 1], Color32::WHITE)),
                refresh_at,
            )),
            completed_at,
        })
        .unwrap();
    images.poll(&ctx);
    let entry = &images.entries[key];
    assert!(entry.texture.is_some());
    assert_eq!(entry.refresh_at, Some(refresh_at));
    assert!(!entry.needs_refresh(loaded_at));
    assert!(entry.needs_refresh(refresh_at));
    assert!(entry.needs_refresh(completed_at));
}

#[test]
fn stale_fallback_uses_a_bounded_retry_delay() {
    let now = Instant::now();
    let unix_now = 1000;
    for fetched_at in [unix_now - CACHE_TTL.as_secs(), 0, unix_now + 1, u64::MAX] {
        let refresh_at = refresh_deadline(fetched_at, unix_now, now);
        assert_eq!(refresh_at, now + STALE_RETRY_DELAY);
        let entry = Entry {
            refresh_at: Some(refresh_at),
            ..Entry::default()
        };
        assert!(!entry.needs_refresh(now));
        assert!(!entry.needs_refresh(refresh_at - Duration::from_nanos(1)));
        assert!(entry.needs_refresh(refresh_at));
    }
}

#[test]
fn upload_targets_are_bucketed_bounded_and_hidpi_aware() {
    assert_eq!(upload_target(Vec2::splat(1.0), 1.0), 128);
    assert_eq!(upload_target(Vec2::new(160.0, 225.0), 1.0), 256);
    assert_eq!(upload_target(Vec2::new(160.0, 225.0), 2.0), 512);
    assert_eq!(upload_target(Vec2::new(1100.0, 250.0), 1.0), 1600);
    assert_eq!(upload_target(Vec2::splat(10000.0), 4.0), 1600);
}

#[test]
fn cached_preview_arrives_before_revalidation_and_is_retained_on_errors() {
    let runtime = Arc::new(Runtime::new().unwrap());
    for outcome in 0..5 {
        let mut images = Images::new(Arc::clone(&runtime));
        let ctx = egui::Context::default();
        let key = "art";
        let old_bytes = png(16, 16);
        let refreshed = match outcome {
            0 => Err("offline".into()),
            1 => Ok((old_bytes.clone(), 0)), // Backend stale fallback.
            2 => Ok((b"invalid image".to_vec(), now())),
            3 => Ok((png(32, 16), now())),
            _ => Ok((old_bytes.clone(), now())),
        };
        images.entries.insert(
            key.into(),
            Entry {
                loading: true,
                request_id: 7,
                ..Entry::default()
            },
        );
        let (release, delayed) = tokio::sync::oneshot::channel();
        let task = runtime.spawn(run_image_request(
            std::future::ready(Ok(Some((old_bytes, 0)))),
            async move { delayed.await.unwrap() },
            images.sender.clone(),
            Arc::clone(&images.request_slots),
            Arc::clone(&images.decode_slots),
            ctx.clone(),
            true,
            LoadedImage {
                key: key.into(),
                result: Err("pending".into()),
                finished: false,
                completed_at: Instant::now(),
                request_id: 7,
                target: 128,
                source_edge: 0,
            },
        ));
        images.tasks.insert(key.into(), task.abort_handle());
        // The fresh future cannot resolve until after the preview is painted.
        let preview = runtime.block_on(images.receiver.recv()).unwrap();
        assert!(!preview.finished);
        images.sender.try_send(preview).unwrap();
        images.poll(&ctx);
        let entry = &images.entries[key];
        let preview_id = entry.texture.as_ref().unwrap().id();
        assert_eq!(entry.texture.as_ref().unwrap().resolution(), [16, 16]);
        assert!(entry.loading);
        assert!(!entry.needs_refresh(Instant::now() + CACHE_TTL));
        assert_eq!(images.tasks.len(), 1);
        assert!(!task.is_finished());
        assert_eq!(
            images.request_slots.available_permits(),
            *REQUEST_CAPACITY - 1
        );
        assert_eq!(images.decode_slots.available_permits(), *DECODE_CAPACITY);
        release.send(refreshed).unwrap();
        runtime.block_on(task).unwrap();
        let completion = runtime.block_on(images.receiver.recv()).unwrap();
        assert!(completion.finished);
        let completed_at = completion.completed_at;
        if outcome == 4 {
            assert!(matches!(completion.result, Ok((None, _))));
        }
        images.sender.try_send(completion).unwrap();
        images.poll(&ctx);
        let entry = &images.entries[key];
        assert!(!entry.loading);
        assert!(images.tasks.is_empty());
        if outcome < 3 {
            assert_eq!(entry.texture.as_ref().unwrap().id(), preview_id);
            assert!(entry.error.is_some());
            assert_eq!(entry.refresh_at, Some(completed_at + STALE_RETRY_DELAY));
            assert!(!entry.needs_refresh(completed_at));
        } else if outcome == 3 {
            assert_ne!(entry.texture.as_ref().unwrap().id(), preview_id);
            assert_eq!(entry.texture.as_ref().unwrap().resolution(), [32, 16]);
            assert!(entry.error.is_none());
        } else {
            assert_eq!(entry.texture.as_ref().unwrap().id(), preview_id);
            assert!(entry.error.is_none());
            assert!(entry.refresh_at.unwrap() > completed_at + STALE_RETRY_DELAY);
        }
        assert_eq!(images.request_slots.available_permits(), *REQUEST_CAPACITY);
        assert_eq!(images.decode_slots.available_permits(), *DECODE_CAPACITY);
    }
}

#[test]
fn resident_texture_revalidation_skips_cached_preview_and_retains_on_error() {
    let runtime = Arc::new(Runtime::new().unwrap());
    let mut images = Images::new(Arc::clone(&runtime));
    let ctx = egui::Context::default();
    let texture = ctx.load_texture(
        "resident",
        egui::ColorImage::filled([2, 2], Color32::WHITE),
        egui::TextureOptions::LINEAR,
    );
    let id = texture.id();
    images.entries.insert(
        "art".into(),
        Entry {
            texture: Some(texture),
            loading: true,
            ..Entry::default()
        },
    );
    runtime.block_on(run_image_request(
        async { panic!("a resident texture must not be replaced by a cached preview") },
        std::future::ready(Err("offline".into())),
        images.sender.clone(),
        Arc::clone(&images.request_slots),
        Arc::clone(&images.decode_slots),
        ctx.clone(),
        false,
        LoadedImage {
            key: "art".into(),
            result: Err("pending".into()),
            finished: false,
            completed_at: Instant::now(),
            request_id: 0,
            target: 128,
            source_edge: 0,
        },
    ));
    images.poll(&ctx);
    let entry = &images.entries["art"];
    assert_eq!(entry.texture.as_ref().unwrap().id(), id);
    assert!(!entry.loading);
    assert_eq!(entry.error.as_deref(), Some("offline"));
    assert!(!entry.needs_refresh(Instant::now()));
}

#[test]
fn fresh_cached_preview_finishes_without_polling_network_future() {
    let runtime = Arc::new(Runtime::new().unwrap());
    let mut images = Images::new(Arc::clone(&runtime));
    let fetched_at = now() - 30;
    runtime.block_on(run_image_request(
        std::future::ready(Ok(Some((png(16, 8), fetched_at)))),
        async { panic!("fresh cache must not fetch or decode twice") },
        images.sender.clone(),
        Arc::clone(&images.request_slots),
        Arc::clone(&images.decode_slots),
        egui::Context::default(),
        true,
        LoadedImage {
            key: "art".into(),
            result: Err("pending".into()),
            finished: false,
            completed_at: Instant::now(),
            request_id: 1,
            target: 128,
            source_edge: 0,
        },
    ));
    let result = images.receiver.try_recv().unwrap();
    assert!(result.finished);
    let (pixels, deadline) = result.result.unwrap();
    assert_eq!(pixels.unwrap().resolution(), [16, 8]);
    assert!(deadline <= Instant::now() + CACHE_TTL - Duration::from_secs(30));
    assert!(images.receiver.try_recv().is_err());
}

fn png(width: u32, height: u32) -> Vec<u8> {
    let mut bytes = Cursor::new(Vec::new());
    image::DynamicImage::new_rgba8(width, height)
        .write_to(&mut bytes, image::ImageFormat::Png)
        .unwrap();
    bytes.into_inner()
}

#[test]
fn preview_decode_shares_the_original_compressed_allocation() {
    let runtime = Runtime::new().unwrap();
    let bytes = png(16, 8);
    let original = bytes.as_ptr();
    let shared = Arc::new(bytes);
    let worker = Arc::clone(&shared);
    assert_eq!(worker.as_ptr(), original);
    assert!(Arc::ptr_eq(&shared, &worker));
    let slots = Arc::new(Semaphore::new(1));
    let (pixels, edge) = runtime
        .block_on(decode_with_permit(worker, 128, Arc::clone(&slots)))
        .unwrap();
    assert_eq!(pixels.source_size(), Vec2::new(16.0, 8.0));
    assert_eq!(edge, 16);
    assert_eq!(shared.as_ptr(), original);
    assert_eq!(shared.as_slice(), png(16, 8));
    assert_eq!(Arc::strong_count(&shared), 1);
    assert_eq!(slots.available_permits(), 1);
}

#[test]
fn direct_color_conversion_matches_rgba_expansion() {
    use image::{DynamicImage, ImageBuffer, Luma, LumaA, Rgb, Rgba};

    for image in [
        DynamicImage::ImageRgb8(ImageBuffer::from_pixel(2, 1, Rgb([12, 89, 234]))),
        DynamicImage::ImageLuma8(ImageBuffer::from_pixel(2, 1, Luma([127]))),
        DynamicImage::ImageLumaA8(ImageBuffer::from_pixel(2, 1, LumaA([214, 93]))),
        DynamicImage::ImageRgba8(ImageBuffer::from_pixel(2, 1, Rgba([38, 65, 234, 93]))),
        DynamicImage::ImageLuma16(ImageBuffer::from_pixel(2, 1, Luma([32_000]))),
    ] {
        let rgba = image.to_rgba8();
        let expected = egui::ColorImage::from_rgba_unmultiplied([2, 1], rgba.as_raw());
        assert_eq!(into_color_image(image), expected);
    }
}

#[test]
fn decode_matches_thumbnail_pixels_for_resized_and_original_images() {
    for rgba in [false, true] {
        let mut original = image::RgbaImage::new(9, 5);
        for (x, y, pixel) in original.enumerate_pixels_mut() {
            *pixel = image::Rgba([x as u8 * 23, y as u8 * 41, 150, (x * 19 + y * 7) as u8]);
        }
        let original = if rgba {
            image::DynamicImage::ImageRgba8(original)
        } else {
            image::DynamicImage::ImageRgb8(image::DynamicImage::ImageRgba8(original).into_rgb8())
        };
        let mut bytes = Cursor::new(Vec::new());
        original
            .write_to(&mut bytes, image::ImageFormat::Png)
            .unwrap();
        for target in [4, 9, 16] {
            let expected = original.thumbnail(target.min(9), target.min(9)).to_rgba8();
            let expected = egui::ColorImage::from_rgba_unmultiplied(
                [expected.width() as usize, expected.height() as usize],
                expected.as_raw(),
            );
            let (actual, edge) = decode(bytes.get_ref(), target).unwrap();
            assert_eq!(edge, 9);
            assert_eq!(actual.resolution(), expected.resolution());
            assert_eq!(actual.pixels(), expected.pixels());
        }
    }
}

#[test]
fn decode_upgrades_without_upscaling_or_retrying_small_sources() {
    let bytes = png(900, 450);
    let (small, source_edge) = decode(&bytes, 256).unwrap();
    assert_eq!(small.resolution(), [256, 128]);
    let ctx = egui::Context::default();
    let mut entry = Entry {
        texture: Some(ctx.load_texture("upgrade", small, egui::TextureOptions::LINEAR)),
        attempted_target: 256,
        source_edge,
        ..Entry::default()
    };
    assert!(!entry.needs_upgrade(256));
    assert!(entry.needs_upgrade(512));
    entry.loading = true;
    assert!(!entry.needs_upgrade(1024));
    entry.loading = false;
    let (large, _) = decode(&bytes, 1024).unwrap();
    assert_eq!(large.resolution(), [900, 450]);
    entry.attempted_target = 1024;
    assert!(!entry.needs_upgrade(1600));
    let (tiny, edge) = decode(&png(40, 20), 512).unwrap();
    assert_eq!(tiny.resolution(), [40, 20]);
    entry.attempted_target = 512;
    entry.source_edge = edge;
    assert!(!entry.needs_upgrade(1600));
}

#[test]
fn artwork_completion_bursts_yield_after_the_count_or_byte_budget() {
    for (sizes, expected_first) in [
        ([[2, 2], [2, 2], [2, 2]], 2),
        ([[1024, 512], [2, 2], [2, 2]], 1),
    ] {
        let mut images = Images::new(Arc::new(Runtime::new().unwrap()));
        let (sender, receiver) = tokio::sync::mpsc::channel(sizes.len());
        images.sender = sender;
        images.receiver = receiver;
        let ctx = egui::Context::default();
        let now = Instant::now();
        for (index, size) in sizes.into_iter().enumerate() {
            let key = format!("art-{index}");
            images.entries.insert(key.clone(), Entry::default());
            images
                .sender
                .try_send(LoadedImage {
                    key,
                    result: Ok((
                        Some(egui::ColorImage::filled(size, Color32::WHITE)),
                        now + CACHE_TTL,
                    )),
                    finished: true,
                    completed_at: now,
                    request_id: 0,
                    target: 1024,
                    source_edge: 1024,
                })
                .unwrap();
        }

        animation_frame(&ctx, 1.0, |ctx| images.poll(ctx));
        assert_eq!(images.receiver.len(), sizes.len() - expected_first);
        for (index, (_, entry)) in images.entries.iter().enumerate() {
            assert_eq!(entry.texture.is_some(), index < expected_first);
        }

        animation_frame(&ctx, 1.02, |ctx| images.poll(ctx));
        assert!(images.receiver.is_empty());
        assert!(
            images
                .entries
                .iter()
                .all(|(_, entry)| entry.texture.is_some())
        );
    }
}

#[test]
fn offscreen_completions_and_stale_generations_do_not_stick() {
    let mut images = Images::new(Arc::new(Runtime::new().unwrap()));
    let ctx = egui::Context::default();
    images.entries.insert(
        "art".into(),
        Entry {
            request_id: 2,
            ..Entry::default()
        },
    );
    let completion = |request_id| LoadedImage {
        finished: true,
        key: "art".into(),
        request_id,
        target: 128,
        source_edge: 2,
        completed_at: Instant::now(),
        result: Ok((
            Some(egui::ColorImage::filled([2, 2], Color32::WHITE)),
            Instant::now() + CACHE_TTL,
        )),
    };
    images.sender.try_send(completion(1)).unwrap();
    images.poll(&ctx);
    assert!(images.entries["art"].texture.is_none());
    images.sender.try_send(completion(2)).unwrap();
    images.poll(&ctx);
    let id = images.entries["art"].texture.as_ref().unwrap().id();
    let (_, frees) = crate::frontend::tests::run_pass_with_texture_frees(
        &ctx,
        egui::RawInput::default(),
        |ctx| images.finish_frame(ctx),
    );
    assert!(images.entries.is_empty());
    assert!(frees.contains(&id));
    images.sender.try_send(completion(2)).unwrap();
    images.poll(&ctx);
    assert!(images.entries.is_empty());
}

#[test]
fn finish_frame_under_budget_keeps_residents_but_cancels_obsolete_work() {
    let runtime = Arc::new(Runtime::new().unwrap());
    let mut images = Images::new(Arc::clone(&runtime));
    let ctx = egui::Context::default();
    images.entries.insert(
        "resident".into(),
        Entry {
            texture: Some(ctx.load_texture(
                "resident",
                egui::ColorImage::filled([2, 2], Color32::WHITE),
                egui::TextureOptions::LINEAR,
            )),
            ..Entry::default()
        },
    );
    images.entries.insert(
        "obsolete".into(),
        Entry {
            loading: true,
            ..Entry::default()
        },
    );
    let task = runtime.spawn(std::future::pending::<()>());
    images.tasks.insert("obsolete".into(), task.abort_handle());
    images.finish_frame(&ctx);
    assert_eq!(images.entries.len(), 1);
    assert!(images.entries.contains_key("resident"));
    assert!(images.tasks.is_empty());
    assert!(runtime.block_on(task).unwrap_err().is_cancelled());
}

#[test]
fn replacing_and_clearing_after_paint_defers_texture_release() {
    let mut images = Images::new(Arc::new(Runtime::new().unwrap()));
    let ctx = egui::Context::default();
    let mut old_id = None;
    let mut new_id = None;
    let (_, frees) = crate::frontend::tests::run_pass_with_texture_frees(
        &ctx,
        egui::RawInput::default(),
        |ctx| {
            let texture = ctx.load_texture(
                "old",
                egui::ColorImage::filled([2, 2], Color32::WHITE),
                egui::TextureOptions::LINEAR,
            );
            old_id = Some(texture.id());
            images.entries.insert(
                "art".into(),
                Entry {
                    texture: Some(texture),
                    refresh_at: Some(Instant::now() + CACHE_TTL),
                    ..Entry::default()
                },
            );
            ctx.root_ui(|ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    images.paint(
                        ui,
                        &ImageType::ImageUrl("art".into()),
                        Vec2::splat(30.0),
                        "",
                    );
                })
            });
            images
                .sender
                .try_send(LoadedImage {
                    finished: true,
                    key: "art".into(),
                    request_id: 0,
                    target: 256,
                    source_edge: 300,
                    completed_at: Instant::now(),
                    result: Ok((
                        Some(egui::ColorImage::filled([3, 3], Color32::WHITE)),
                        Instant::now() + CACHE_TTL,
                    )),
                })
                .unwrap();
            images.poll(ctx);
            new_id = Some(images.entries["art"].texture.as_ref().unwrap().id());
            images.clear();
            images.finish_frame(ctx);
            assert_eq!(images.retired.len(), 2);
        },
    );
    assert!(!frees.contains(&old_id.unwrap()));
    assert!(!frees.contains(&new_id.unwrap()));
    let (_, frees) = crate::frontend::tests::run_pass_with_texture_frees(
        &ctx,
        egui::RawInput::default(),
        |ctx| images.poll(ctx),
    );
    assert!(frees.contains(&old_id.unwrap()));
    assert!(frees.contains(&new_id.unwrap()));
    assert!(images.retired.is_empty());
}

#[test]
fn larger_widgets_upgrade_one_url_entry_and_keep_the_old_texture() {
    // Do not drive the runtime: inspect requests without doing network I/O.
    let runtime = Arc::new(
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap(),
    );
    let mut images = Images::new(runtime);
    let ctx = egui::Context::default();
    let texture = ctx.load_texture(
        "small",
        egui::ColorImage::filled([128, 64], Color32::WHITE),
        egui::TextureOptions::LINEAR,
    );
    let old_id = texture.id();
    let key = "https://example.invalid/upgrade.png";
    let deadline = Instant::now() + Duration::from_secs(12);
    images.entries.insert(
        key.into(),
        Entry {
            texture: Some(texture),
            attempted_target: 128,
            source_edge: 1200,
            refresh_at: Some(deadline),
            ..Entry::default()
        },
    );
    let _ = crate::frontend::tests::run_pass(&ctx, egui::RawInput::default(), |ctx| {
        ctx.root_ui(|ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                for source in [
                    ImageType::ImageUrl("https://example.invalid/upgrade.png".into()),
                    ImageType::CachedImage("https://example.invalid/upgrade.png".into()),
                ] {
                    images.paint(ui, &source, Vec2::new(350.0, 80.0), "");
                }
            })
        });
        images.finish_frame(ctx);
    });
    assert_eq!(images.entries.len(), 1);
    assert_eq!(images.tasks.len(), 1);
    let entry = &images.entries[key];
    assert_eq!(entry.attempted_target, 512);
    assert_eq!(entry.texture.as_ref().unwrap().id(), old_id);
    assert!(entry.loading);
    images
        .sender
        .try_send(LoadedImage {
            finished: true,
            key: key.into(),
            request_id: entry.request_id,
            target: 512,
            source_edge: 1200,
            completed_at: Instant::now(),
            result: Ok((
                Some(egui::ColorImage::filled([512, 256], Color32::WHITE)),
                deadline,
            )),
        })
        .unwrap();
    images.poll(&ctx);
    let entry = &images.entries[key];
    assert_eq!(entry.refresh_at, Some(deadline));
    assert_eq!(entry.texture.as_ref().unwrap().resolution(), [512, 256]);
    assert!(!entry.needs_upgrade(512));
    assert!(entry.needs_upgrade(1024));
}

#[test]
fn viewport_resize_coalesces_only_size_upgrades() {
    // Leave tasks unpolled so request scheduling cannot perform network I/O.
    let runtime = Arc::new(
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap(),
    );
    let mut images = Images::new(runtime);
    let ctx = egui::Context::default();
    let start = Instant::now();
    let texture = ctx.load_texture(
        "resident",
        egui::ColorImage::filled([128, 64], Color32::WHITE),
        egui::TextureOptions::LINEAR,
    );
    let old_id = texture.id();
    images.entries.insert(
        "art".into(),
        Entry {
            texture: Some(texture),
            attempted_target: 128,
            source_edge: 2000,
            refresh_at: Some(start + CACHE_TTL),
            ..Entry::default()
        },
    );
    images.observe_viewport(Vec2::new(800.0, 600.0), start);
    assert!(images.resize_settle_at.is_none());
    for (millis, width, target) in [(10, 900.0, 256), (80, 1000.0, 512), (140, 1200.0, 1024)] {
        let now = start + Duration::from_millis(millis);
        images.observe_viewport(Vec2::new(width, 600.0), now);
        images.request_if_needed(&ctx, "art", target, now);
        assert_eq!(images.next_request, 0);
        assert!(images.tasks.is_empty());
        assert_eq!(images.entries["art"].texture.as_ref().unwrap().id(), old_id);
    }
    let deadline = start + Duration::from_millis(290);
    // An unchanged viewport must not extend the deadline.
    images.observe_viewport(Vec2::new(1200.0, 600.0), deadline - Duration::from_nanos(1));
    images.request_if_needed(&ctx, "art", 1024, deadline - Duration::from_nanos(1));
    assert_eq!(images.next_request, 0);
    images.request_if_needed(&ctx, "art", 1024, deadline);
    assert_eq!(images.next_request, 1);
    assert_eq!(images.entries["art"].attempted_target, 1024);
    assert_eq!(images.entries["art"].texture.as_ref().unwrap().id(), old_id);
}
