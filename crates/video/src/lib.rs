use anyhow::{Context, Result, bail};
use std::{
    io::{Read, Write},
    process::{Child, Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
use url::Url;

const WIDTH: usize = 960;
const HEIGHT: usize = 540;
const FRAME_BYTES: usize = WIDTH * HEIGHT * 4;

#[derive(Default)]
struct Frames {
    latest: Option<Vec<u8>>,
    motion_until: Option<Instant>,
    ended: bool,
}

pub struct Feed {
    child: Child,
    frames: Arc<Mutex<Frames>>,
    motion_enabled: Arc<AtomicBool>,
}

impl Feed {
    /// Return the newest complete BGRA frame, if one arrived since last poll.
    pub fn poll(&mut self) -> Result<Option<Vec<u8>>> {
        if let Some(frame) = self.frames.lock().unwrap().latest.take() {
            return Ok(Some(frame));
        }
        if let Some(status) = self.child.try_wait()? {
            let frames = self.frames.lock().unwrap();
            if frames.ended {
                bail!("FFmpeg exited with {status}");
            }
        }
        Ok(None)
    }

    pub fn motion(&mut self, enabled: bool) {
        self.motion_enabled.store(enabled, Ordering::Relaxed);
        if !enabled {
            self.frames.lock().unwrap().motion_until = None;
        }
    }

    pub fn detected(&self) -> bool {
        self.motion_enabled.load(Ordering::Relaxed)
            && self
                .frames
                .lock()
                .unwrap()
                .motion_until
                .is_some_and(|until| until > Instant::now())
    }
}

impl Drop for Feed {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn playlist(uri: &str, user: &str, password: &str) -> Result<String> {
    let mut url = Url::parse(uri).context("invalid RTSP URL")?;
    if !matches!(url.scheme(), "rtsp" | "rtsps") || url.host_str().is_none() {
        bail!("URL must use rtsp or rtsps and include a host");
    }
    url.set_username(user)
        .map_err(|_| anyhow::anyhow!("invalid RTSP username"))?;
    url.set_password((!password.is_empty()).then_some(password))
        .map_err(|_| anyhow::anyhow!("invalid RTSP password"))?;
    // URI goes through ffconcat's single-quoted parser. Percent encode its quote delimiter.
    let source = url.as_str().replace('\'', "%27");
    let script = format!(
        "ffconcat version 1.0\nfile '{source}'\noption rtsp_transport tcp\noption timeout 5000000\n"
    );
    Ok(script)
}

pub fn start(uri: &str, user: &str, password: &str) -> Result<Feed> {
    let script = playlist(uri, user, password)?;
    let mut child = Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-protocol_whitelist",
            "pipe,rtsp,rtsps,tcp,tls,rtp",
            "-safe",
            "0",
            "-f",
            "concat",
            "-i",
            "pipe:0",
            "-an",
            "-sn",
            "-dn",
            "-vf",
            "fps=15,scale=960:540:force_original_aspect_ratio=decrease,pad=960:540:(ow-iw)/2:(oh-ih)/2",
            "-pix_fmt",
            "bgra",
            "-f",
            "rawvideo",
            "pipe:1",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .context("could not start ffmpeg")?;
    child
        .stdin
        .take()
        .context("ffmpeg stdin unavailable")?
        .write_all(script.as_bytes())?;
    let mut stdout = child.stdout.take().context("ffmpeg stdout unavailable")?;
    let frames = Arc::new(Mutex::new(Frames::default()));
    let motion_enabled = Arc::new(AtomicBool::new(false));
    let reader_frames = Arc::clone(&frames);
    let reader_motion = Arc::clone(&motion_enabled);
    thread::Builder::new()
        .name("rtsp-frame-reader".into())
        .spawn(move || {
            let mut frame = vec![0; FRAME_BYTES];
            let mut previous = Vec::new();
            loop {
                if stdout.read_exact(&mut frame).is_err() {
                    reader_frames.lock().unwrap().ended = true;
                    break;
                }
                if reader_motion.load(Ordering::Relaxed) {
                    let sample = sample_luma(&frame);
                    if previous.len() == sample.len() && has_motion(&previous, &sample) {
                        reader_frames.lock().unwrap().motion_until =
                            Some(Instant::now() + Duration::from_millis(750));
                    }
                    previous = sample;
                } else {
                    previous.clear();
                }
                reader_frames.lock().unwrap().latest = Some(frame.clone());
            }
        })
        .context("could not start frame reader")?;
    Ok(Feed {
        child,
        frames,
        motion_enabled,
    })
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
    fn playlist_escapes_credentials_and_rejects_other_protocols() {
        assert!(start("http://camera/live", "u", "p").is_err());
        let input = playlist("rtsp://camera/live", "a@b", "p'ass").unwrap();
        assert_eq!(
            input.lines().nth(1),
            Some("file 'rtsp://a%40b:p%27ass@camera/live'")
        );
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
