use super::*;

fn render_sidebar(
    app: &mut Zanui,
    ctx: &egui::Context,
    size: egui::Vec2,
    events: Vec<egui::Event>,
) -> egui::FullOutput {
    run_pass(
        ctx,
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            events,
            ..Default::default()
        },
        |ctx| {
            ctx.root_ui(|ui| app.sidebar(ui));
        },
    )
}

fn text_rect(output: &egui::FullOutput, label: &str) -> Option<egui::Rect> {
    output.shapes.iter().find_map(|shape| match &shape.shape {
        egui::Shape::Text(text) if text.galley.text() == label => {
            Some(egui::Rect::from_min_size(text.pos, text.galley.size()))
        }
        _ => None,
    })
}

#[test]
fn page_headers_and_breadcrumbs_are_not_selectable() {
    let mut app = shelf_app();
    app.view = View::Settings;
    let ctx = egui::Context::default();
    configure_style(&ctx);
    let mut render = |events| {
        run_pass(
            &ctx,
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    vec2(1440.0, 900.0),
                )),
                events,
                ..Default::default()
            },
            |ctx| {
                ctx.root_ui(|ui| {
                    ui.style_mut().interaction.selectable_labels = true;
                    app.topbar(ui);
                    egui::CentralPanel::default().show(ui, |ui| {
                        super::super::widgets::page_header(
                            ui,
                            Some("Kicker"),
                            "Page title",
                            "Page subtitle",
                        );
                        ui.label("Page body");
                    });
                });
            },
        )
    };
    let output = render(vec![]);
    for (label, cursor) in [
        ("Settings", egui::CursorIcon::Default),
        ("KICKER", egui::CursorIcon::Default),
        ("Page title", egui::CursorIcon::Default),
        ("Page subtitle", egui::CursorIcon::Default),
        ("Page body", egui::CursorIcon::Text),
    ] {
        let pos = text_rect(&output, label).expect(label).center();
        let hover = render(vec![egui::Event::PointerMoved(pos)]);
        assert_eq!(hover.platform_output.cursor_icon, cursor, "{label}");
    }
    let search = ctx
        .read_response(egui::Id::unique("anime-search"))
        .unwrap()
        .rect
        .center();
    let hover = render(vec![egui::Event::PointerMoved(search)]);
    assert_eq!(hover.platform_output.cursor_icon, egui::CursorIcon::Text);
}

#[test]
fn sidebar_footer_keeps_account_settings_and_notifications_at_bottom_without_status_text() {
    for size in [
        vec2(320.0, 360.0),
        vec2(1100.0, 900.0),
        vec2(1600.0, 1200.0),
    ] {
        let mut app = shelf_app();
        app.images.set_paused(true);
        let ctx = egui::Context::default();
        configure_style(&ctx);
        render_sidebar(&mut app, &ctx, size, vec![]);
        let output = render_sidebar(&mut app, &ctx, size, vec![]);
        let account = ctx
            .read_response(egui::Id::unique("sidebar-account"))
            .unwrap()
            .rect;
        let bell = ctx
            .read_response(egui::Id::unique("sidebar-notifications"))
            .unwrap()
            .rect;
        let settings = text_rect(&output, "Settings").expect("Missing footer Settings");
        assert!((account.center().y - bell.center().y).abs() < 1.0);
        assert!(account.right() <= bell.left());
        assert!(
            bell.right() <= if size.x < 1100.0 { 160.0 } else { 192.0 },
            "size={size:?}, account={account:?}, bell={bell:?}"
        );
        assert!(account.bottom() < size.y && account.top() > size.y - 160.0);
        assert!(settings.bottom() < account.top());
        assert!(text_rect(&output, "WORKSPACE").is_none());
        assert!(text_rect(&output, "Local library · 0 titles").is_none());
        assert!(text_rect(&output, "Opening library…").is_none());
    }
}

#[test]
fn sidebar_notification_button_opens_popup_without_navigation_and_account_remains_clickable() {
    let mut app = shelf_app();
    app.images.set_paused(true);
    let ctx = egui::Context::default();
    configure_style(&ctx);
    let size = vec2(1100.0, 900.0);
    render_sidebar(&mut app, &ctx, size, vec![]);
    render_sidebar(&mut app, &ctx, size, vec![]);
    let bell = ctx
        .read_response(egui::Id::unique("sidebar-notifications"))
        .unwrap()
        .rect
        .center();
    let click = |pos| {
        vec![
            egui::Event::PointerMoved(pos),
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            },
        ]
    };
    render_sidebar(&mut app, &ctx, size, click(bell));
    let output = render_sidebar(&mut app, &ctx, size, vec![]);
    assert!(egui::Popup::is_any_open(&ctx));
    let heading = text_rect(&output, "Notifications").expect("Missing notification heading");
    assert!(
        heading.height() <= 18.0,
        "Notification heading must stay compact"
    );
    assert!(text_rect(&output, "No notifications yet.").is_some());
    assert_eq!(app.view, View::Home);
    let settings = text_rect(&output, "Notification settings")
        .expect("Missing notification settings link")
        .center();
    render_sidebar(&mut app, &ctx, size, click(settings));
    assert_eq!(app.view, View::Settings);
    let settings_output = crate::frontend::tests::run_ui(
        &ctx,
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            ..Default::default()
        },
        |ui| {
            app.workspace.settings(ui, None);
        },
    );
    assert!(text_rect(&settings_output, "Notification preferences").is_some());
    assert!(!egui::Popup::is_any_open(&ctx));
    render_sidebar(&mut app, &ctx, size, vec![]);
    let account = ctx
        .read_response(egui::Id::unique("sidebar-account"))
        .unwrap()
        .rect
        .center();
    render_sidebar(&mut app, &ctx, size, click(account));
    assert_eq!(app.view, View::Account);
}
