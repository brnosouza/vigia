use super::*;
use ::image::{Frame, RgbaImage};
use std::sync::Arc;

pub(super) struct Player {
    name: String,
    session: Option<Arc<onvif::Session>>,
    feed: video::Feed,
    frame: Option<Arc<RenderImage>>,
    error: Option<String>,
}

impl Player {
    pub(super) fn open(camera: Camera) -> anyhow::Result<Self> {
        let password = camera.password()?;
        let session = if camera.url.starts_with("rtsp://") {
            None
        } else {
            Some(Arc::new(onvif::connect(
                &camera.url,
                &camera.user,
                &password,
            )?))
        };
        let uri = session.as_ref().map_or(&camera.url, |s| &s.uri);
        let feed = video::start(uri, &camera.user, &password)?;
        Ok(Self {
            name: camera.name,
            session,
            feed,
            frame: None,
            error: None,
        })
    }

    pub(super) fn render(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Viewer>,
        message: &str,
        _busy: bool,
    ) -> Div {
        if self.error.is_none() {
            match self.feed.poll() {
                Ok(Some(data)) => {
                    let frame = RgbaImage::from_raw(960, 540, data).expect("decoder frame size");
                    let image = Arc::new(RenderImage::new([Frame::new(frame)]));
                    if let Some(old) = self.frame.replace(image) {
                        let _ = window.drop_image(old);
                    }
                }
                Err(e) => {
                    self.error = Some(format!(
                        "{e}. Check URL, credentials and camera availability."
                    ))
                }
                Ok(None) => {}
            }
            window.request_animation_frame();
        }
        let header = row()
            .justify_between()
            .child(div().text_xl().child(self.name.clone()))
            .child(
                Button::new("back")
                    .label("Back to cameras")
                    .on_click(cx.listener(|s, _, w, cx| {
                        if let Some(old) = s.player.take().and_then(|p| p.frame) {
                            let _ = w.drop_image(old);
                        }
                        s.message.clear();
                        cx.notify();
                    })),
            );
        let mut screen = div()
            .flex()
            .flex_1()
            .min_h_0()
            .items_center()
            .justify_center()
            .bg(rgb(0x06090d))
            .rounded_lg()
            .overflow_hidden();
        if let Some(e) = &self.error {
            screen = screen.child(e.clone());
        } else if let Some(frame) = &self.frame {
            screen = screen.child(
                img(frame.clone())
                    .size_full()
                    .object_fit(ObjectFit::Contain),
            );
        } else {
            screen = screen.child("Waiting for video…");
        }
        let mode = if self.session.as_ref().is_some_and(|s| s.ptz) {
            "ONVIF PTZ"
        } else {
            "Digital"
        };
        column()
            .size_full()
            .bg(rgb(0x101418))
            .text_color(rgb(0xe6edf3))
            .p_5()
            .child(header)
            .child(screen)
            .child(div().text_color(rgb(0xffbd86)).child(message.to_owned()))
            .child(mode)
    }
}
