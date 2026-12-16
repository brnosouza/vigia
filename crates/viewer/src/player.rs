use super::*;
use ::image::{Frame, RgbaImage};
use std::sync::Arc;

pub(super) struct Player {
    crop: Crop,
    scroll: f32,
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
            scroll: 0.,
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

    fn step(viewer: &mut Viewer, cx: &mut Context<Viewer>, x: i32, y: i32, z: i32) {
        if viewer.busy {
            return;
        }
        let Some(p) = viewer.player.as_mut() else {
            return;
        };
        if p.error.is_some() || p.frame.is_none() {
            return;
        }
        if p.hardware {
            let session = p.session.clone().unwrap();
            viewer.job(
                cx,
                move || session.step(x as f32 * 0.5, y as f32 * 0.5, z as f32 * 0.5),
                |_, (), _| {},
            );
        } else {
            p.crop.step(x, y, z);
            cx.notify();
        }
    }

    pub(super) fn render(
        &self,
        cx: &mut Context<Viewer>,
        focus: &FocusHandle,
        message: &str,
        busy: bool,
    ) -> Div {
        let enabled = *self.motion.borrow();
        let alert = enabled && self.detected && self.error.is_none();
        let motion = Button::new("motion")
            .icon(IconName::Bell)
            .when(enabled, |b| b.primary())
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
        let header = row().flex_wrap().justify_between().child(
            Button::new("back")
                .ghost()
                .icon(IconName::ArrowLeft)
                .label(tr("Cameras"))
                .tooltip(tr("Back to cameras"))
                .on_click(cx.listener(|s, _, w, cx| {
                    if let Some(old) = s.player.take().and_then(|p| p.frame) {
                        let _ = w.drop_image(old);
                    }
                    s.message.clear();
                    cx.notify();
                })),
        );
        let header = header
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_lg()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(self.name.clone()),
            )
            .child(motion);
        let mut screen = div()
            .relative()
            .on_scroll(cx.listener(|s, event: &ScrollEvent, _, cx| {
                if s.busy {
                    return;
                }
                let Some(p) = s.player.as_mut() else { return };
                let zoom = wheel_step(&mut p.scroll, event.delta);
                if zoom != 0 {
                    Self::step(s, cx, 0, 0, zoom)
                }
            }))
            .flex()
            .flex_1()
            .min_h_0()
            .items_center()
            .justify_center()
            .bg(rgb(0x06090d))
            .text_color(rgb(0xe6edf3))
            .border_2()
            .border_color(rgb(if alert { 0xffb581 } else { 0x06090d }))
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
        if alert {
            screen = screen.child(
                row()
                    .absolute()
                    .top_3()
                    .left_3()
                    .gap_2()
                    .px_3()
                    .py_1()
                    .rounded_full()
                    .bg(rgb(0xffb581))
                    .text_color(rgb(0x241509))
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(IconName::Bell)
                    .child(tr("Motion detected")),
            );
        }
        let ready = !busy && self.frame.is_some() && self.error.is_none();
        let action = |label: &'static str, icon: IconName, x, y, z| {
            let disabled = !ready
                || (!self.hardware
                    && ((self.crop.level == 0 && z <= 0) || (self.crop.level == 3 && z > 0)));
            Button::new(label)
                .icon(icon)
                .accessibility_label(tr(label))
                .tooltip(tr(label))
                .disabled(disabled)
                .on_click(cx.listener(move |s, _, _, cx| Self::step(s, cx, x, y, z)))
        };
        let pad = row()
            .gap_1()
            .child(action("Left", IconName::ArrowLeft, -1, 0, 0))
            .child(
                column()
                    .gap_1()
                    .child(action("Up", IconName::ArrowUp, 0, 1, 0))
                    .child(action("Down", IconName::ArrowDown, 0, -1, 0)),
            )
            .child(action("Right", IconName::ArrowRight, 1, 0, 0));
        let zoom = row()
            .gap_2()
            .child(action("Zoom −", IconName::Minus, 0, 0, -1))
            .child(div().w_12().text_center().child(if self.hardware {
                "Zoom".into()
            } else {
                format!("{}×", self.crop.scale())
            }))
            .child(action("Zoom +", IconName::Plus, 0, 0, 1));
        let mut mode = column().items_center().gap_1();
        if self.session.as_ref().is_some_and(|s| s.ptz) {
            let mut modes = row().gap_1();
            for (hardware, label) in [(true, "Camera PTZ"), (false, "Digital")] {
                modes = modes.child(
                    Button::new(label)
                        .label(tr(label))
                        .when(self.hardware == hardware, |b| b.primary())
                        .disabled(busy)
                        .on_click(cx.listener(move |s, _, _, cx| {
                            let p = s.player.as_mut().unwrap();
                            p.hardware = hardware;
                            p.crop = Crop::default();
                            p.scroll = 0.;
                            s.message.clear();
                            cx.notify();
                        })),
                );
            }
            mode = mode.child(modes);
        } else {
            mode = mode.child(tr("Digital zoom"));
        }
        let hint = if !self.hardware && self.crop.level == 0 {
            "Zoom in to pan"
        } else {
            "Arrow keys to pan"
        };
        let controls = row()
            .justify_between()
            .bg(cx.theme().secondary)
            .rounded_lg()
            .px_4()
            .py_2()
            .child(pad)
            .child(
                mode.child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(tr(hint)),
                ),
            )
            .child(
                column().items_center().gap_1().child(zoom).child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(tr("Scroll to zoom")),
                ),
            );
        column()
            .track_focus(focus)
            .on_key_down(cx.listener(|s, event: &KeyDownEvent, _, cx| {
                if event.keystroke.modifiers.modified() || event.is_held {
                    return;
                }
                let (x, y) = match event.keystroke.key.as_str() {
                    "left" => (-1, 0),
                    "right" => (1, 0),
                    "up" => (0, 1),
                    "down" => (0, -1),
                    _ => return,
                };
                Self::step(s, cx, x, y, 0);
            }))
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .p_4()
            .child(header)
            .child(screen)
            .when(!message.is_empty(), |d| {
                d.child(
                    div()
                        .text_color(cx.theme().danger)
                        .child(message.to_owned()),
                )
            })
            .child(controls)
    }
}

// One step per wheel notch. Accumulate smaller trackpad deltas.
fn wheel_step(total: &mut f32, delta: ScrollDelta) -> i32 {
    let dy = match delta {
        ScrollDelta::Lines(p) => p.y,
        ScrollDelta::Pixels(p) => f32::from(p.y) / 48.,
    };
    if *total * dy < 0. {
        *total = 0.;
    }
    *total += dy;
    if total.abs() < 1. {
        return 0;
    }
    let direction = total.signum() as i32;
    *total = 0.;
    direction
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
    use super::{Crop, RgbaImage, wheel_step};
    use gpui::{ScrollDelta, point, px};
    #[rstest::rstest]
    #[case(1., 1)]
    #[case(-4.,-1)]
    #[case(0., 0)]
    fn wheel_limits_zoom_to_one_step(#[case] lines: f32, #[case] expected: i32) {
        pretty_assertions::assert_eq!(
            wheel_step(&mut 0., ScrollDelta::Lines(point(0., lines))),
            expected
        );
    }
    #[rstest::rstest]
    fn touchpad_accumulates_in_one_direction() {
        let mut total = 0.;
        let steps = [36., -24., -24.]
            .map(|y| wheel_step(&mut total, ScrollDelta::Pixels(point(px(0.), px(y)))));
        pretty_assertions::assert_eq!(steps, [0, 0, -1]);
    }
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
