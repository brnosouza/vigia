use super::*;
use ::image::{Frame, RgbaImage};
use std::sync::Arc;

pub(super) struct Player {
    crop: Crop,
    hardware: bool,
    motion: bool,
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
            crop: Crop::default(),
            motion: false,
            hardware: session.as_ref().is_some_and(|s| s.ptz),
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
        busy: bool,
    ) -> Div {
        if self.error.is_none() {
            match self.feed.poll() {
                Ok(Some(data)) => {
                    let frame = RgbaImage::from_raw(960, 540, data).expect("decoder frame size");
                    let frame = self.crop.apply(frame);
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
        let alert = self.feed.detected() && self.error.is_none();
        let motion = Button::new("motion")
            .label(if self.motion {
                "Motion detection on"
            } else {
                "Motion detection off"
            })
            .on_click(cx.listener(|s, _, _, cx| {
                let p = s.player.as_mut().unwrap();
                p.motion = !p.motion;
                p.feed.motion(p.motion);
                cx.notify();
            }));
        let header = row()
            .justify_between()
            .child(div().flex_1().truncate().text_xl().child(self.name.clone()))
            .when(alert, |r| {
                r.child(div().text_color(rgb(0xffb581)).child("Motion detected"))
            })
            .child(motion)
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
            .when(alert, |d| d.border_2().border_color(rgb(0xffb581)))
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
        let mut controls = row().flex_wrap().justify_center().gap_2();
        if self.session.as_ref().is_some_and(|s| s.ptz) {
            controls = controls.child(
                Button::new("mode")
                    .label(if self.hardware {
                        "Camera PTZ"
                    } else {
                        "Digital"
                    })
                    .disabled(busy)
                    .on_click(cx.listener(|s, _, _, cx| {
                        let p = s.player.as_mut().unwrap();
                        p.hardware = !p.hardware;
                        p.crop = Crop::default();
                        cx.notify();
                    })),
            );
        }
        if !self.hardware {
            controls = controls.child(format!("Digital {}×", self.crop.scale()));
        }
        for (label, x, y, z) in [
            ("Left", -1, 0, 0),
            ("Right", 1, 0, 0),
            ("Up", 0, 1, 0),
            ("Down", 0, -1, 0),
            ("Zoom −", 0, 0, -1),
            ("Zoom +", 0, 0, 1),
        ] {
            let disabled = busy
                || (!self.hardware
                    && (self.crop.level == 0 && z <= 0 || self.crop.level == 3 && z > 0));
            controls = controls.child(Button::new(label).label(label).disabled(disabled).on_click(
                cx.listener(move |s, _, _, cx| {
                    let player = s.player.as_mut().unwrap();
                    if player.hardware {
                        let session = player.session.clone().unwrap();
                        s.job(
                            cx,
                            move || session.step(x as f32 * 0.5, y as f32 * 0.5, z as f32 * 0.5),
                            |_, ()| {},
                        );
                    } else {
                        player.crop.step(x, y, z);
                        cx.notify();
                    }
                }),
            ));
        }
        column()
            .size_full()
            .bg(rgb(0x101418))
            .text_color(rgb(0xe6edf3))
            .p_5()
            .child(header)
            .child(screen)
            .child(div().text_color(rgb(0xffbd86)).child(message.to_owned()))
            .child(controls)
    }
}

#[derive(Default)]
struct Crop {
    level: i32,
    x: i32,
    y: i32,
}

impl Crop {
    fn scale(&self) -> i32 {
        self.level + 1
    }
    fn step(&mut self, x: i32, y: i32, z: i32) {
        self.level = (self.level + z).clamp(0, 3);
        let (w, h) = (960 / self.scale(), 540 / self.scale());
        self.x = (self.x + x * w / 4).clamp(-(960 - w) / 2, (960 - w) / 2);
        self.y = (self.y - y * h / 4).clamp(-(540 - h) / 2, (540 - h) / 2);
    }
    fn apply(&self, frame: RgbaImage) -> RgbaImage {
        if self.level == 0 {
            return frame;
        }
        let (w, h) = (960 / self.scale(), 540 / self.scale());
        ::image::imageops::crop_imm(
            &frame,
            ((960 - w) / 2 + self.x) as u32,
            ((540 - h) / 2 + self.y) as u32,
            w as u32,
            h as u32,
        )
        .to_image()
    }
}

#[cfg(test)]
mod tests {
    use super::{Crop, RgbaImage};
    #[rstest::rstest]
    #[case(1,(480,270))]
    #[case(8,(240,135))]
    #[case(-1,(960,540))]
    fn pan_stays_inside_frame(#[case] zoom: i32, #[case] size: (u32, u32)) {
        let mut crop = Crop::default();
        crop.step(0, 0, zoom);
        for _ in 0..30 {
            crop.step(-1, 1, 0)
        }
        pretty_assertions::assert_eq!(crop.apply(RgbaImage::new(960, 540)).dimensions(), size);
        crop.step(0, 0, -3);
        pretty_assertions::assert_eq!((crop.x, crop.y), (0, 0));
    }
}
