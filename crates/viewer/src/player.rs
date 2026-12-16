use super::*;
use ::image::{Frame, RgbaImage};
use std::sync::Arc;

pub(super) struct Player {
    crop: Crop,
    hardware: bool,
    motion: tokio::sync::watch::Sender<bool>,
    detected: bool,
    name: String,
    session: Option<Arc<onvif::Session>>,
    _playback: Task<()>,
    frame: Option<Arc<RenderImage>>,
    error: Option<String>,
}

type Connection = (String, Option<Arc<onvif::Session>>, video::Feed);
impl Player {
    pub(super) fn open(camera: Camera, settings: Settings) -> anyhow::Result<Connection> {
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
        let threshold = match settings.sensitivity {
            catalog::Sensitivity::Low => 48,
            catalog::Sensitivity::Medium => 24,
            catalog::Sensitivity::High => 12,
        };
        let feed = video::start(uri, &camera.user, &password, threshold)?;
        feed.motion.send_replace(settings.motion);
        Ok((camera.name, session, feed))
    }

    pub(super) fn start((name, session, mut feed): Connection, cx: &mut Context<Viewer>) -> Self {
        // Dropping the task closes the receiver and interrupts FFmpeg reads.
        let playback = cx.spawn(async move |this, cx| {
            while let Some(result) = feed.frames.recv().await {
                if this
                    .update(cx, |s, cx| {
                        let Some(player) = s.player.as_mut() else {
                            return;
                        };
                        match result {
                            Ok(frame) => {
                                let pixels = RgbaImage::from_raw(960, 540, frame.pixels)
                                    .expect("decoder frame size");
                                let image = Arc::new(RenderImage::new([Frame::new(
                                    player.crop.apply(pixels),
                                )]));
                                if let Some(old) = player.frame.replace(image) {
                                    cx.drop_image(old, None);
                                }
                                player.detected = frame.detected;
                            }
                            Err(e) => {
                                player.error = Some(format!(
                                    "{}. {}",
                                    tr(&e.to_string()),
                                    tr("Check URL, credentials and camera availability.")
                                ))
                            }
                        }
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        });
        Self {
            crop: Crop::default(),
            motion: feed.motion,
            detected: false,
            hardware: session.as_ref().is_some_and(|s| s.ptz),
            name,
            session,
            _playback: playback,
            frame: None,
            error: None,
        }
    }

    pub(super) fn render(&self, cx: &mut Context<Viewer>, message: &str, busy: bool) -> Div {
        let enabled = *self.motion.borrow();
        let alert = enabled && self.detected && self.error.is_none();
        let motion = Button::new("motion")
            .label(if enabled {
                tr("Motion detection on")
            } else {
                tr("Motion detection off")
            })
            .on_click(cx.listener(|s, _, _, cx| {
                let p = s.player.as_mut().unwrap();
                p.motion.send_modify(|v| *v = !*v);
                p.detected = false;
                cx.notify();
            }));
        let header = row()
            .flex_wrap()
            .justify_between()
            .child(div().flex_1().truncate().text_xl().child(self.name.clone()))
            .when(alert, |r| {
                r.child(
                    div()
                        .text_color(cx.theme().danger)
                        .child(tr("Motion detected")),
                )
            })
            .child(motion)
            .child(
                Button::new("back")
                    .label(tr("Back to cameras"))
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
            .text_color(rgb(0xe6edf3))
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
            screen = screen.child(tr("Waiting for video…"));
        }
        let mut controls = row().flex_wrap().justify_center().gap_2();
        if self.session.as_ref().is_some_and(|s| s.ptz) {
            controls = controls.child(
                Button::new("mode")
                    .label(if self.hardware {
                        tr("Camera PTZ")
                    } else {
                        tr("Digital")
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
            controls = controls.child(format!("{} {}×", tr("Digital"), self.crop.scale()));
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
            controls = controls.child(
                Button::new(label)
                    .label(tr(label))
                    .disabled(disabled)
                    .on_click(cx.listener(move |s, _, _, cx| {
                        let player = s.player.as_mut().unwrap();
                        if player.hardware {
                            let session = player.session.clone().unwrap();
                            s.job(
                                cx,
                                move || {
                                    session.step(x as f32 * 0.5, y as f32 * 0.5, z as f32 * 0.5)
                                },
                                |_, (), _| {},
                            );
                        } else {
                            player.crop.step(x, y, z);
                            cx.notify();
                        }
                    })),
            );
        }
        column()
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .p_5()
            .child(header)
            .child(screen)
            .child(
                div()
                    .text_color(cx.theme().danger)
                    .child(message.to_owned()),
            )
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
