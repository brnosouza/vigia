use anyhow::{Context, Result, ensure};
use ffmpeg::{
    format::Pixel,
    frame::Video,
    software::scaling::{Context as Scaler, Flags},
};
use ffmpeg_next as ffmpeg;
use std::{
    thread,
    time::{Duration, Instant},
};
use tokio::sync::{mpsc, watch};
use url::Url;

const WIDTH: usize = 960;
const HEIGHT: usize = 540;

pub struct Frame {
    pub pixels: Vec<u8>,
    pub detected: bool,
}

pub struct Feed {
    pub frames: mpsc::Receiver<Result<Frame>>,
    pub motion: watch::Sender<bool>,
}

fn channels() -> (Feed, mpsc::Sender<Result<Frame>>, watch::Receiver<bool>) {
    let (tx, frames) = mpsc::channel(1);
    let (motion, enabled) = watch::channel(false);
    (Feed { frames, motion }, tx, enabled)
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

pub fn start(uri: &str, user: &str, password: &str, threshold: u8) -> Result<Feed> {
    let url = stream_url(uri, user, password)?;
    ffmpeg::init()?;
    // Native logs can contain authenticated stream URLs.
    ffmpeg::log::set_level(ffmpeg::log::Level::Quiet);
    let (feed, tx, enabled) = channels();
    thread::Builder::new()
        .name("rtsp-decoder".into())
        .spawn(move || {
            if let Err(error) = decode(&url, &tx, enabled, threshold) {
                let _ = tx.blocking_send(Err(error));
            }
        })?;
    Ok(feed)
}

fn decode(
    url: &Url,
    frames: &mpsc::Sender<Result<Frame>>,
    enabled: watch::Receiver<bool>,
    threshold: u8,
) -> Result<()> {
    let mut options = ffmpeg::Dictionary::new();
    options.set("rtsp_transport", "tcp");
    options.set("timeout", "5000000");
    options.set("protocol_whitelist", "rtsp,rtsps,tcp,tls,rtp");
    let owner = frames.clone();
    let mut input = ffmpeg::format::input_with_interrupt_and_dictionary(
        url.as_str(),
        move || owner.is_closed(),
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
    let mut motion_until = Instant::now();
    let mut next = Instant::now();
    let mut frame = Video::empty();
    while !frames.is_closed() {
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
            // Skip scaling while the UI still has an unread frame.
            let Ok(slot) = frames.try_reserve() else {
                continue;
            };
            let data = convert(&frame, &mut scaler)?;
            if *enabled.borrow() {
                let sample = sample_luma(&data);
                if !previous.is_empty() && has_motion(&previous, &sample, threshold) {
                    motion_until = now + Duration::from_millis(750);
                }
                previous = sample;
            } else {
                previous.clear();
                motion_until = now;
            }
            slot.send(Ok(Frame {
                pixels: data,
                detected: motion_until > now,
            }));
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

fn has_motion(old: &[u8], new: &[u8], threshold: u8) -> bool {
    let changed = old
        .iter()
        .zip(new)
        .filter(|(a, b)| a.abs_diff(**b) > threshold)
        .count();
    changed * 100 >= old.len()
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    #[rstest::rstest]
    fn feed_bounds_queue_and_signals_shutdown() {
        let (feed, tx, enabled) = channels();
        assert_eq!(*enabled.borrow(), false);
        feed.motion.send(true).unwrap();
        assert_eq!(*enabled.borrow(), true);
        tx.try_reserve().unwrap().send(Ok(Frame {
            pixels: vec![],
            detected: false,
        }));
        assert!(matches!(
            tx.try_reserve(),
            Err(mpsc::error::TrySendError::Full(_))
        ));
        drop(feed);
        assert!(tx.is_closed());
    }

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
        assert!(start("http://camera/live", "u", "p", 24).is_err());
        let input = stream_url("rtsp://camera/live", "a@b", "p'ass").unwrap();
        assert_eq!(input.as_str(), "rtsp://a%40b:p'ass@camera/live");
    }

    #[rstest::rstest]
    #[case(12, true)]
    #[case(24, false)]
    #[case(48, false)]
    fn sensitivity_controls_luminance_threshold(#[case] threshold: u8, #[case] detected: bool) {
        assert_eq!(has_motion(&[0; 100], &[18; 100], threshold), detected);
    }

    #[rstest::rstest]
    #[case(24, 100, false)]
    #[case(25, 1, false)]
    #[case(25, 2, true)]
    fn motion_threshold(#[case] delta: u8, #[case] count: usize, #[case] detected: bool) {
        let mut samples = [0; 200];
        samples[..count].fill(delta);
        assert_eq!(has_motion(&[0; 200], &samples, 24), detected);
    }
}
