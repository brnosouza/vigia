use gpui::{prelude::*, *};
use gpui_component::{Root, Theme, ThemeMode};

struct Viewer;
impl Render for Viewer {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().bg(rgb(0x101418)).p_6().child("Cameras")
    }
}

fn main() -> anyhow::Result<()> {
    Application::new().run(|cx| {
        gpui_component::init(cx);
        Theme::change(ThemeMode::Dark, None, cx);
        cx.on_window_closed(|cx| {
            if cx.windows().is_empty() {
                cx.quit()
            }
        })
        .detach();
        cx.open_window(
            WindowOptions {
                titlebar: Some(TitlebarOptions {
                    title: Some("ONVIF Viewer".into()),
                    ..Default::default()
                }),
                window_min_size: Some(size(px(600.), px(480.))),
                ..Default::default()
            },
            |window, cx| {
                let view = cx.new(|_| Viewer);
                cx.new(|cx| Root::new(view, window, cx))
            },
        )
        .expect("open viewer window");
        cx.activate(true);
    });
    Ok(())
}
