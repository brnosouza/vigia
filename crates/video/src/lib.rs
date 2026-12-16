use anyhow::{Context, Result, ensure};
use ffmpeg::{
    format::Pixel,
    frame::Video,
    software::scaling::{Context as Scaler, Flags},
};
use ffmpeg_next as ffmpeg;
use std::{
    sync::{Arc, Mutex, Weak},
    thread,
    time::{Duration, Instant},
};
use url::Url;

const WIDTH: usize = 960;
const HEIGHT: usize = 540;

#[derive(Default)]
struct Frames {
    latest: Option<Vec<u8>>,
    error: Option<anyhow::Error>,
    motion: bool,
    motion_until: Option<Instant>,
}

pub struct Feed(Arc<Mutex<Frames>>);

impl Feed {
    pub fn poll(&mut self) -> Result<Option<Vec<u8>>> {
        let mut frames = self.0.lock().unwrap();
        if let Some(frame) = frames.latest.take() {
            return Ok(Some(frame));
        }
        if let Some(error) = frames.error.take() {
            return Err(error);
        }
        Ok(None)
    }

    pub fn motion(&mut self, enabled: bool) {
        let mut frames = self.0.lock().unwrap();
        frames.motion = enabled;
        frames.motion_until = None;
    }

    pub fn detected(&self) -> bool {
        self.0
            .lock()
            .unwrap()
            .motion_until
            .is_some_and(|until| until > Instant::now())
    }
}

fn stream_url(uri: &str, user: &str, password: &str) -> Result<Url> {
    let mut url = Url::parse(uri).context("invalid RTSP URL")?;
    ensure!(
        matches!(url.scheme(), "rtsp" | "rtsps") && url.host_str().is_some(),
        "expected RTSP URL with host"
    );
    url.set_username(user)
        .map_err(|_| anyhow::anyhow!("invalid RTSP username"))?;
    url.set_password((!password.is_empty()).then_some(password))
        .map_err(|_| anyhow::anyhow!("invalid RTSP password"))?;
    Ok(url)
}

pub fn start(uri: &str, user: &str, password: &str) -> Result<Feed> {
    let url = stream_url(uri, user, password)?;
    ffmpeg::init()?;
    // Native logs can contain authenticated stream URLs.
    ffmpeg::log::set_level(ffmpeg::log::Level::Quiet);
    let feed = Feed(Arc::default());
    let frames = Arc::downgrade(&feed.0);
    thread::Builder::new()
        .name("rtsp-decoder".into())
        .spawn(move || {
            if let Err(error) = decode(&url, &frames)
                && let Some(out) = frames.upgrade()
            {
                out.lock().unwrap().error = Some(error);
            }
        })?;
    Ok(feed)
}

fn decode(url: &Url, frames: &Weak<Mutex<Frames>>) -> Result<()> {
    let mut options = ffmpeg::Dictionary::new();
    options.set("rtsp_transport", "tcp");
    options.set("timeout", "5000000");
    options.set("protocol_whitelist", "rtsp,rtsps,tcp,tls,rtp");
    let owner = frames.clone();
    let mut input = ffmpeg::format::input_with_interrupt_and_dictionary(
        url.as_str(),
        move || owner.strong_count() == 0,
        options,
    )
    .context("Cannot open RTSP stream")?;
    let stream = input
        .streams()
        .best(ffmpeg::media::Type::Video)
        .context("No video track")?;
    let index = stream.index();
    let mut decoder = ffmpeg::codec::context::Context::from_parameters(stream.parameters())?
        .decoder()
        .video()?;
    let mut scaler = None;
    let mut previous = Vec::new();
    let mut next = Instant::now();
    let mut frame = Video::empty();
    while frames.strong_count() > 0 {
        let mut packet = ffmpeg::Packet::empty();
        packet.read(&mut input).context("RTSP stream ended")?;
        if packet.stream() != index {
            continue;
        }
        decoder.send_packet(&packet)?;
        loop {
            match decoder.receive_frame(&mut frame) {
                Err(ffmpeg::Error::Other {
                    errno: ffmpeg::error::EAGAIN,
                }) => break,
                result => result?,
            }
            let now = Instant::now();
            if now < next {
                continue;
            }
            next = now + Duration::from_secs_f32(1. / 15.);
            let data = convert(&frame, &mut scaler)?;
            let Some(out) = frames.upgrade() else {
                return Ok(());
            };
            let mut out = out.lock().unwrap();
            if out.motion {
                let sample = sample_luma(&data);
                if !previous.is_empty() && has_motion(&previous, &sample) {
                    out.motion_until = Some(now + Duration::from_millis(750));
                }
                previous = sample;
            } else {
                previous.clear();
            }
            out.latest = Some(data);
        }
    }
    Ok(())
}

fn convert(frame: &Video, scaler: &mut Option<Scaler>) -> Result<Vec<u8>> {
    let (w, h) = (frame.width(), frame.height());
    ensure!(w > 0 && h > 0, "Empty video frame");
    if scaler.as_ref().is_none_or(|s| {
        (s.input().width, s.input().height, s.input().format) != (w, h, frame.format())
    }) {
        let scale = (WIDTH as f64 / w as f64).min(HEIGHT as f64 / h as f64);
        *scaler = Some(Scaler::get(
            frame.format(),
            w,
            h,
            Pixel::BGRA,
            (w as f64 * scale).round().max(1.) as u32,
            (h as f64 * scale).round().max(1.) as u32,
            Flags::BILINEAR,
        )?);
    }
    let mut scaled = Video::empty();
    scaler.as_mut().unwrap().run(frame, &mut scaled)?;
    let (w, h) = (scaled.width() as usize, scaled.height() as usize);
    // libswscale may pad rows. Center the active pixels on the viewer canvas.
    let mut data = vec![0; WIDTH * HEIGHT * 4];
    for (y, row) in scaled.data(0).chunks(scaled.stride(0)).take(h).enumerate() {
        let start = (((HEIGHT - h) / 2 + y) * WIDTH + (WIDTH - w) / 2) * 4;
        data[start..start + w * 4].copy_from_slice(&row[..w * 4]);
    }
    Ok(data)
}

fn sample_luma(frame: &[u8]) -> Vec<u8> {
    // Sample every 16th pixel. BGRA luminance approximation avoids full-frame motion cost.
    frame
        .as_chunks::<64>()
        .0
        .iter()
        .map(|px| ((px[2] as u16 * 77 + px[1] as u16 * 150 + px[0] as u16 * 29) >> 8) as u8)
        .collect()
}

fn has_motion(old: &[u8], new: &[u8]) -> bool {
    let changed = old
        .iter()
        .zip(new)
        .filter(|(a, b)| a.abs_diff(**b) > 24)
        .count();
    changed * 100 >= old.len()
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    #[rstest::rstest]
    #[case(160, 90, 0, 0)]
    #[case(100, 100, 210, 0)]
    #[case(200, 50, 0, 150)]
    fn scales_and_centers_video(
        #[case] width: u32,
        #[case] height: u32,
        #[case] left: usize,
        #[case] top: usize,
    ) {
        let mut frame = Video::new(Pixel::BGRA, width, height);
        frame.data_mut(0).fill(255);
        let data = convert(&frame, &mut None).unwrap();
        assert_eq!(data.len(), WIDTH * HEIGHT * 4);
        let first = (top * WIDTH + left) * 4;
        assert_eq!(data.iter().position(|&v| v != 0), Some(first));
        assert_eq!(data.iter().rev().position(|&v| v != 0), Some(first));
    }

    #[rstest::rstest]
    fn stream_url_encodes_credentials_and_rejects_other_protocols() {
        assert!(start("http://camera/live", "u", "p").is_err());
        let input = stream_url("rtsp://camera/live", "a@b", "p'ass").unwrap();
        assert_eq!(input.as_str(), "rtsp://a%40b:p'ass@camera/live");
    }

    #[rstest::rstest]
    #[case(24, 100, false)]
    #[case(25, 1, false)]
    #[case(25, 2, true)]
    fn motion_threshold(#[case] delta: u8, #[case] count: usize, #[case] detected: bool) {
        let mut samples = [0; 200];
        samples[..count].fill(delta);
        assert_eq!(has_motion(&[0; 200], &samples), detected);
    }
}
