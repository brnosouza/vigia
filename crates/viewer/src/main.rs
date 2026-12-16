use catalog::Camera;
use gpui::{prelude::*, *};
use gpui_component::{
    Disableable, Root, Theme, ThemeMode,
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

mod player;
struct Viewer {
    player: Option<player::Player>,
    cameras: Vec<Camera>,
    form: Option<[Entity<InputState>; 4]>,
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
fn panel() -> Div {
    column()
        .bg(rgb(0x1a2027))
        .border_1()
        .border_color(rgb(0x303943))
        .rounded_lg()
        .p_4()
}

impl Viewer {
    fn new() -> Self {
        let (cameras, message) = match catalog::load() {
            Ok(list) => (list, String::new()),
            Err(e) => (vec![], tr(&e.to_string())),
        };
        Self {
            cameras,
            player: None,
            form: None,
            found: vec![],
            busy: false,
            message,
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

    fn add_form(&self, fields: &[Entity<InputState>; 4], cx: &mut Context<Self>) -> Div {
        let mut form = panel().w_full().max_w(px(560.)).gap_4().child(
            row()
                .justify_between()
                .child(div().text_xl().child(tr("Add camera")))
                .child(
                    Button::new("discover")
                        .label(tr("Discover on LAN"))
                        .disabled(self.busy)
                        .on_click(cx.listener(|s, _, _, cx| {
                            s.job(cx, onvif::discover, |s, list, _| {
                                if list.is_empty() {
                                    s.message = tr("No cameras found. Enter device URL manually.")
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
                        if let Some(fields) = &s.form {
                            fields[1].update(cx, |f, cx| f.set_value(url.clone(), w, cx));
                        }
                        s.found.clear();
                        cx.notify();
                    })),
            );
        }
        for (field, label) in fields.iter().zip([
            "Camera name",
            "ONVIF device URL or RTSP stream",
            "Username",
            "Password",
        ]) {
            form = form.child(
                column()
                    .gap_1()
                    .child(tr(label))
                    .child(Input::new(field).disabled(self.busy)),
            );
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
                        .label(tr("Save camera"))
                        .disabled(self.busy)
                        .on_click(cx.listener(|s, _, _, cx| {
                            let [name, url, user, password] = s
                                .form
                                .as_ref()
                                .unwrap()
                                .each_ref()
                                .map(|f| f.read(cx).value());
                            s.job(
                                cx,
                                move || catalog::add(&name, &url, &user, &password),
                                |s, camera, _| {
                                    s.cameras.push(camera);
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
                panel()
                    .mt_8()
                    .py_12()
                    .items_center()
                    .child(div().text_xl().child(tr("No cameras yet")))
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
                let mut card = panel()
                    .flex_1()
                    .min_w_0()
                    .child(div().text_lg().truncate().child(camera.name.clone()))
                    .child(
                        div()
                            .text_sm()
                            .text_color(rgb(0xa2b0be))
                            .truncate()
                            .child(camera.url.split('?').next().unwrap_or_default().to_owned()),
                    );
                let mut actions = row().justify_end();
                if !confirm {
                    actions = actions.child(
                        Button::new(("watch", i))
                            .primary()
                            .label(tr("Open feed"))
                            .disabled(self.busy)
                            .on_click(cx.listener(move |s, _, _, cx| {
                                let camera = s.cameras[i].clone();
                                s.removing = None;
                                s.job(
                                    cx,
                                    move || player::Player::open(camera),
                                    |s, connection, cx| {
                                        s.player = Some(player::Player::start(connection, cx))
                                    },
                                );
                            })),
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
        if let Some(player) = &mut self.player {
            return player
                .render(cx, &self.message, self.busy)
                .into_any_element();
        }
        let mut header = row().w_full().justify_between().child(
            column()
                .gap_1()
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(0x66dbc4))
                        .child("ONVIF   /   VIEWER"),
                )
                .child(
                    div()
                        .text_2xl()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(format!("{}   {}", tr("Cameras"), self.cameras.len())),
                ),
        );
        if self.form.is_none() {
            header = header.child(
                Button::new("add")
                    .primary()
                    .label(format!("+  {}", tr("Add camera")))
                    .disabled(self.busy)
                    .on_click(cx.listener(|s, _, w, cx| {
                        s.removing = None;
                        s.message.clear();
                        s.found.clear();
                        let fields = ["Front door", "http://192.168.1.20", "Optional"]
                            .map(|hint| cx.new(|cx| InputState::new(w, cx).placeholder(tr(hint))));
                        let [name, url, user] = fields;
                        let password = cx.new(|cx| InputState::new(w, cx).masked(true));
                        name.update(cx, |f, cx| f.focus(w, cx));
                        s.form = Some([name, url, user, password]);
                        cx.notify();
                    })),
            );
        }
        let mut root = column()
            .id("viewer")
            .size_full()
            .overflow_y_scroll()
            .items_center()
            .bg(rgb(0x101418))
            .text_color(rgb(0xe6edf3))
            .p_6()
            .gap_6()
            .child(header);
        if self.busy {
            root = root.child(tr("Working…"))
        }
        if !self.message.is_empty() {
            root = root.child(div().text_color(rgb(0xffb581)).child(self.message.clone()))
        }
        if let Some(fields) = &self.form {
            root.child(self.add_form(fields, cx)).into_any_element()
        } else {
            root.child(self.grid(window, cx)).into_any_element()
        }
    }
}
fn main() {
    let locale = ["LC_ALL", "LC_MESSAGES", "LANG"]
        .into_iter()
        .filter_map(|key| std::env::var(key).ok())
        .find(|v| !v.is_empty())
        .unwrap_or_default();
    gpui_component::set_locale(language(&locale));
    gpui_platform::application().run(|cx| {
        gpui_component::init(cx);
        Theme::change(ThemeMode::Dark, None, cx);
        cx.open_window(
            WindowOptions {
                app_id: Some(env!("CARGO_PKG_NAME").into()),
                titlebar: Some(TitlebarOptions {
                    title: Some("ONVIF Viewer".into()),
                    ..Default::default()
                }),
                window_min_size: Some(size(px(600.), px(480.))),
                ..Default::default()
            },
            |window, cx| {
                let view = cx.new(|_| Viewer::new());
                cx.new(|cx| Root::new(view, window, cx))
            },
        )
        .detach_and_log_err(cx);
        cx.activate(true);
    });
}

fn columns(width: f32) -> usize {
    ((width - 36.) / 340.).floor().max(1.) as usize
}

#[cfg(test)]
mod tests {
    use super::{columns, language};

    #[rstest::rstest]
    fn launcher_matches_wayland_app_id() {
        let desktop = include_str!("../../../assets/onvif-viewer.desktop");
        let id = env!("CARGO_PKG_NAME");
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
