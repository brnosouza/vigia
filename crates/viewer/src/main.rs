use catalog::{Camera, Settings};
use gpui::{prelude::*, *};
use gpui_component::{
    ActiveTheme, Disableable, IconName, Root, Theme, ThemeMode, TitleBar,
    button::*,
    input::{Input, InputState},
};

rust_i18n::i18n!("locales", fallback = "en");

fn tr(text: &str) -> String {
    rust_i18n::t!(text).into_owned()
}

fn language(locale: &str) -> &'static str {
    match locale.split(['_', '-', '.', '@']).next() {
        Some("pt") => "pt-BR",
        _ => "en",
    }
}

const APP_NAME: &str = "Vigia";

mod player;
mod settings;
struct CameraForm {
    index: Option<usize>,
    fields: [Entity<InputState>; 4],
}
struct Viewer {
    feed_focus: FocusHandle,
    settings: Settings,
    draft: Option<Settings>,
    player: Option<player::Player>,
    cameras: Vec<Camera>,
    form: Option<CameraForm>,
    found: Vec<String>,
    busy: bool,
    message: String,
    removing: Option<usize>,
}

fn row() -> Div {
    div().flex().items_center().gap_3()
}
fn column() -> Div {
    div().flex().flex_col().gap_3()
}
fn panel(cx: &App) -> Div {
    column()
        .bg(cx.theme().secondary)
        .border_1()
        .border_color(cx.theme().border)
        .rounded_lg()
        .p_4()
}

impl Viewer {
    fn new(cx: &mut App) -> Self {
        let prefs = Settings::load();
        let settings = prefs.as_ref().copied().unwrap_or_default();
        settings::apply(settings, cx);
        let (cameras, message) = match catalog::load() {
            Ok(list) => (list, String::new()),
            Err(e) => (vec![], tr(&e.to_string())),
        };
        Self {
            feed_focus: cx.focus_handle(),
            settings,
            draft: None,
            cameras,
            player: None,
            form: None,
            found: vec![],
            busy: false,
            message: prefs.err().map(|e| tr(&e.to_string())).unwrap_or(message),
            removing: None,
        }
    }

    fn job<T: Send + 'static>(
        &mut self,
        cx: &mut Context<Self>,
        work: impl FnOnce() -> anyhow::Result<T> + Send + 'static,
        done: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
    ) {
        self.busy = true;
        self.message.clear();
        cx.notify();
        let result = cx.background_executor().spawn(async move { work() });
        cx.spawn(async move |this, cx| {
            let result = result.await;
            let _ = this.update(cx, |s, cx| {
                s.busy = false;
                match result {
                    Ok(value) => done(s, value, cx),
                    Err(e) => s.message = tr(&e.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn open_form(&mut self, index: Option<usize>, w: &mut Window, cx: &mut Context<Self>) {
        self.removing = None;
        self.message.clear();
        self.found.clear();
        let [name, url, user] = ["Front door", "http://192.168.1.20", "Optional"]
            .map(|hint| cx.new(|cx| InputState::new(w, cx).placeholder(tr(hint))));
        let password = cx.new(|cx| InputState::new(w, cx).masked(true));
        if let Some(i) = index {
            let camera = &self.cameras[i];
            name.update(cx, |f, cx| f.set_value(camera.name.clone(), w, cx));
            user.update(cx, |f, cx| f.set_value(camera.user.clone(), w, cx));
        }
        name.update(cx, |f, cx| f.focus(w, cx));
        self.form = Some(CameraForm {
            index,
            fields: [name, url, user, password],
        });
        cx.notify();
    }

    fn camera_form(&self, editor: &CameraForm, cx: &mut Context<Self>) -> Div {
        let mut form = panel(cx).w_full().max_w(px(560.)).gap_4();
        let index = editor.index;
        if let Some(i) = index {
            form = form.child(
                row()
                    .child(IconName::Globe)
                    .child(camera_address(&self.cameras[i].url).1.to_owned()),
            );
        } else {
            form = form.child(
                row()
                    .justify_between()
                    .child(
                        row()
                            .gap_2()
                            .child(IconName::Network)
                            .child(tr("Local network")),
                    )
                    .child(
                        Button::new("discover")
                            .icon(IconName::Search)
                            .label(tr("Discover on LAN"))
                            .disabled(self.busy)
                            .on_click(cx.listener(|s, _, _, cx| {
                                s.job(cx, onvif::discover, |s, list, _| {
                                    if list.is_empty() {
                                        s.message =
                                            tr("No cameras found. Enter device URL manually.")
                                    }
                                    s.found = list;
                                })
                            })),
                    ),
            );
            for (i, url) in self.found.iter().cloned().enumerate() {
                form = form.child(
                    Button::new(("device", i))
                        .label(url.clone())
                        .disabled(self.busy)
                        .on_click(cx.listener(move |s, _, w, cx| {
                            if let Some(editor) = &s.form {
                                editor.fields[1]
                                    .update(cx, |f, cx| f.set_value(url.clone(), w, cx));
                            }
                            s.found.clear();
                            cx.notify();
                        })),
                );
            }
        }
        for (i, (field, label)) in editor
            .fields
            .iter()
            .zip([
                "Camera name",
                "ONVIF device URL or RTSP stream",
                "Username",
                "Password",
            ])
            .enumerate()
        {
            if index.is_some() && i == 1 {
                continue;
            }
            form = form.child(
                column()
                    .gap_1()
                    .child(tr(label))
                    .child(Input::new(field).disabled(self.busy)),
            );
        }
        if index.is_some_and(|i| !self.cameras[i].user.is_empty()) {
            form=form.child(div().text_sm().text_color(cx.theme().muted_foreground).child(tr("Leave the password blank to keep it. Clear both fields to remove credentials.")));
        }
        form.child(
            row()
                .justify_end()
                .child(
                    Button::new("cancel")
                        .label(tr("Cancel"))
                        .disabled(self.busy)
                        .on_click(cx.listener(|s, _, _, cx| {
                            s.form = None;
                            s.message.clear();
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("save")
                        .primary()
                        .label(tr(if index.is_some() {
                            "Save changes"
                        } else {
                            "Save camera"
                        }))
                        .disabled(self.busy)
                        .on_click(cx.listener(move |s, _, _, cx| {
                            let [name, url, user, password] = s
                                .form
                                .as_ref()
                                .unwrap()
                                .fields
                                .each_ref()
                                .map(|f| f.read(cx).value());
                            let existing = index.map(|i| s.cameras[i].clone());
                            s.job(
                                cx,
                                move || {
                                    catalog::save_camera(
                                        existing.as_ref(),
                                        &name,
                                        &url,
                                        &user,
                                        &password,
                                    )
                                },
                                move |s, (camera, warning), _| {
                                    if let Some(i) = index {
                                        s.cameras[i] = camera;
                                    } else {
                                        s.cameras.push(camera);
                                    }
                                    if let Some(warning) = warning {
                                        s.message = tr(warning);
                                    }
                                    s.form = None;
                                },
                            );
                        })),
                ),
        )
    }

    fn grid(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let cols = columns(window.viewport_size().width.into());
        let mut grid = column().w_full();
        if self.cameras.is_empty() {
            grid = grid.child(
                panel(cx)
                    .mt_8()
                    .py_12()
                    .items_center()
                    .child(
                        div()
                            .bg(cx.theme().background)
                            .p_4()
                            .rounded_full()
                            .child(IconName::Network),
                    )
                    .child(
                        div()
                            .text_xl()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(tr("No cameras yet")),
                    )
                    .child(tr(
                        "Add a camera to discover devices or enter a stream URL.",
                    )),
            );
        }
        for (r, cameras) in self.cameras.chunks(cols).enumerate() {
            let mut line = row();
            for (j, camera) in cameras.iter().enumerate() {
                let i = r * cols + j;
                let confirm = self.removing == Some(i);
                let (protocol, address) = camera_address(&camera.url);
                let mut card = panel(cx)
                    .flex_1()
                    .min_w_0()
                    .child(
                        row()
                            .justify_between()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_lg()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .truncate()
                                    .child(camera.name.clone()),
                            )
                            .child(
                                div()
                                    .bg(cx.theme().background)
                                    .px_2()
                                    .py_1()
                                    .rounded_md()
                                    .text_xs()
                                    .child(protocol),
                            ),
                    )
                    .child(
                        row()
                            .gap_2()
                            .text_color(cx.theme().muted_foreground)
                            .child(IconName::Globe)
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_sm()
                                    .child(address.to_owned()),
                            ),
                    );
                let mut actions = row().mt_2().gap_1().flex_wrap().justify_between();
                if !confirm {
                    actions = actions.child(
                        Button::new(("watch", i))
                            .icon(IconName::Play)
                            .primary()
                            .label(tr("Open feed"))
                            .disabled(self.busy)
                            .on_click(cx.listener(move |s, _, window, cx| {
                                window.focus(&s.feed_focus, cx);
                                let camera = s.cameras[i].clone();
                                let settings = s.settings;
                                s.removing = None;
                                s.job(
                                    cx,
                                    move || player::Player::open(camera, settings),
                                    |s, connection, cx| {
                                        s.player = Some(player::Player::start(connection, cx))
                                    },
                                );
                            })),
                    );
                }
                if !confirm {
                    actions = actions.child(
                        Button::new(("edit", i))
                            .label(tr("Edit"))
                            .disabled(self.busy)
                            .on_click(cx.listener(move |s, _, w, cx| s.open_form(Some(i), w, cx))),
                    );
                }
                if confirm {
                    actions = actions.child(
                        Button::new(("keep", i))
                            .label(tr("Cancel"))
                            .disabled(self.busy)
                            .on_click(cx.listener(|s, _, _, cx| {
                                s.removing = None;
                                cx.notify()
                            })),
                    );
                }
                card = card.child(
                    actions.child(
                        Button::new(("remove", i))
                            .when(confirm, |b| b.danger())
                            .when(!confirm, |b| b.ghost())
                            .label(tr(if confirm { "Confirm removal" } else { "Remove" }))
                            .disabled(self.busy)
                            .on_click(cx.listener(move |s, _, _, cx| {
                                if !confirm {
                                    s.removing = Some(i);
                                    cx.notify();
                                    return;
                                }
                                let camera = s.cameras[i].clone();
                                s.job(
                                    cx,
                                    move || camera.remove(),
                                    move |s, warning, _| {
                                        s.message = warning.unwrap_or_default();
                                        s.cameras.remove(i);
                                        s.removing = None;
                                    },
                                );
                            })),
                    ),
                );
                line = line.child(card);
            }
            for _ in cameras.len()..cols {
                line = line.child(div().flex_1())
            }
            grid = grid.child(line);
        }
        grid
    }
}

impl Render for Viewer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let title = TitleBar::new().child(
            row()
                .gap_2()
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .child(
                    div()
                        .size_4()
                        .rounded_full()
                        .border_4()
                        .border_color(rgb(0x38bda9))
                        .bg(rgb(0x122939)),
                )
                .child(APP_NAME),
        );
        column()
            .size_full()
            .gap_0()
            .child(title)
            .child(div().flex_1().min_h_0().child(self.content(window, cx)))
    }
}

impl Viewer {
    fn content(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if let Some(player) = &mut self.player {
            return player
                .render(cx, &self.feed_focus, &self.message, self.busy)
                .into_any_element();
        }
        let mut header = row().w_full().justify_between().child(
            row()
                .child(div().text_2xl().font_weight(FontWeight::SEMIBOLD).child(
                    if self.draft.is_some() {
                        tr("Settings")
                    } else if self.form.as_ref().is_some_and(|f| f.index.is_some()) {
                        tr("Edit camera")
                    } else if self.form.is_some() {
                        tr("Add camera")
                    } else {
                        tr("Cameras")
                    },
                ))
                .when(self.form.is_none() && self.draft.is_none(), |r| {
                    r.child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .rounded_full()
                            .bg(cx.theme().secondary)
                            .px_2()
                            .child(self.cameras.len().to_string()),
                    )
                }),
        );
        if self.form.is_none() && self.draft.is_none() {
            header = header.child(
                row()
                    .child(
                        Button::new("settings")
                            .ghost()
                            .icon(IconName::Settings)
                            .label(tr("Settings"))
                            .disabled(self.busy)
                            .on_click(cx.listener(|s, _, _, cx| {
                                s.removing = None;
                                s.message.clear();
                                s.draft = Some(s.settings);
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("add")
                            .primary()
                            .icon(IconName::Plus)
                            .label(tr("Add camera"))
                            .disabled(self.busy)
                            .on_click(cx.listener(|s, _, w, cx| s.open_form(None, w, cx))),
                    ),
            );
        }
        let mut root = column()
            .id("viewer")
            .size_full()
            .overflow_y_scroll()
            .items_center()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .p_6()
            .gap_6()
            .child(header);
        if self.busy {
            root = root.child(tr("Working…"))
        }
        if !self.message.is_empty() {
            root = root.child(
                div()
                    .text_color(cx.theme().danger)
                    .child(self.message.clone()),
            )
        }
        if let Some(draft) = self.draft {
            root.child(self.settings_menu(draft, cx)).into_any_element()
        } else if let Some(fields) = &self.form {
            root.child(self.camera_form(fields, cx)).into_any_element()
        } else {
            root.child(self.grid(window, cx)).into_any_element()
        }
    }
}
fn window_options() -> WindowOptions {
    WindowOptions {
        app_id: Some(env!("CARGO_PKG_NAME").into()),
        titlebar: Some(TitlebarOptions {
            title: Some(APP_NAME.into()),
            ..TitleBar::title_bar_options()
        }),
        #[cfg(target_os = "linux")]
        window_decorations: Some(WindowDecorations::Client),
        window_min_size: Some(size(px(600.), px(480.))),
        ..TitleBar::window_options()
    }
}

#[cfg(target_os = "macos")]
actions!(vigia, [Quit]);

fn main() {
    gpui_platform::application()
        .with_quit_mode(QuitMode::LastWindowClosed)
        .with_assets(gpui_kit_assets::Assets)
        .run(|cx| {
            gpui_component::init(cx);
            let viewer = Viewer::new(cx);
            #[cfg(target_os = "macos")]
            {
                cx.on_action(|_: &Quit, cx| cx.quit());
                cx.bind_keys([
                    KeyBinding::new("cmd-q", Quit, None),
                    KeyBinding::new("cmd-w", Quit, None),
                ]);
                cx.set_menus([
                    Menu::new(APP_NAME).items([MenuItem::action(tr("Quit Vigia"), Quit)])
                ]);
            }
            cx.open_window(window_options(), move |window, cx| {
                let view = cx.new(|_| viewer);
                cx.new(|cx| Root::new(view, window, cx))
            })
            .detach_and_log_err(cx);
            cx.activate(true);
        });
}

// Keep stream paths, tokens and credentials out of the camera grid.
fn camera_address(url: &str) -> (&'static str, &str) {
    let (scheme, rest) = url.split_once("://").unwrap_or_default();
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    (
        if scheme == "rtsp" { "RTSP" } else { "ONVIF" },
        authority.rsplit('@').next().unwrap_or_default(),
    )
}

fn columns(width: f32) -> usize {
    ((width - 36.) / 340.).floor().max(1.) as usize
}

#[cfg(test)]
mod tests {
    use super::{columns, language};

    #[rstest::rstest]
    #[case(
        "rtsp://user:pass@cam.local:554/secret?token=private",
        "RTSP",
        "cam.local:554"
    )]
    #[case("https://[::1]:8043/onvif/device_service", "ONVIF", "[::1]:8043")]
    fn grid_shows_only_camera_endpoint(
        #[case] url: &str,
        #[case] kind: &str,
        #[case] endpoint: &str,
    ) {
        pretty_assertions::assert_eq!(super::camera_address(url), (kind, endpoint));
    }

    #[cfg(target_os = "linux")]
    #[rstest::rstest]
    fn wayland_window_owns_its_titlebar() {
        let options = super::window_options();
        assert!(matches!(
            options.window_decorations,
            Some(gpui::WindowDecorations::Client)
        ));
        assert!(options.app_owns_titlebar_drag);
        pretty_assertions::assert_eq!(
            options.titlebar.unwrap().title.as_deref(),
            Some(super::APP_NAME)
        );
    }

    #[rstest::rstest]
    fn mac_bundle_matches_release_binary() {
        let plist = include_str!("../../../assets/Info.plist");
        let xml = roxmltree::Document::parse_with_options(
            plist,
            roxmltree::ParsingOptions {
                allow_dtd: true,
                ..Default::default()
            },
        )
        .unwrap();
        for (key, value) in [
            ("CFBundleExecutable", env!("CARGO_PKG_NAME")),
            ("CFBundleName", super::APP_NAME),
            ("CFBundleShortVersionString", env!("CARGO_PKG_VERSION")),
        ] {
            let value_node = xml
                .descendants()
                .find(|n| n.has_tag_name("key") && n.text() == Some(key))
                .unwrap()
                .next_sibling_element()
                .unwrap();
            pretty_assertions::assert_eq!(value_node.text(), Some(value));
        }
    }

    #[rstest::rstest]
    fn launcher_matches_wayland_app_id() {
        let desktop = include_str!("../../../assets/vigia.desktop");
        let id = env!("CARGO_PKG_NAME");
        pretty_assertions::assert_eq!(
            desktop.lines().find_map(|line| line.strip_prefix("Name=")),
            Some(super::APP_NAME)
        );
        for key in ["Icon=", "Exec="] {
            pretty_assertions::assert_eq!(
                desktop.lines().find_map(|line| line.strip_prefix(key)),
                Some(id)
            );
        }
    }

    #[rstest::rstest]
    #[case("pt_BR.UTF-8", "Câmeras")]
    #[case("pt-BR", "Câmeras")]
    #[case("en_US.UTF-8", "Cameras")]
    #[case("C", "Cameras")]
    fn translates_desktop_locale(#[case] locale: &str, #[case] expected: &str) {
        pretty_assertions::assert_eq!(
            rust_i18n::t!("Cameras", locale = language(locale)).as_ref(),
            expected
        );
    }

    #[rstest::rstest]
    #[case(600., 1)]
    #[case(800., 2)]
    #[case(1200., 3)]
    fn grid_fits_window(#[case] width: f32, #[case] count: usize) {
        pretty_assertions::assert_eq!(columns(width), count);
    }
}
