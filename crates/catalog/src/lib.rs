use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::Write,
    path::PathBuf,
    process::{Command, Stdio},
};
use uuid::Uuid;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Camera {
    pub id: String,
    pub name: String,
    pub url: String,
    pub user: String,
}

fn catalog_path() -> Result<PathBuf> {
    let home = std::env::var_os("HOME").context("HOME is unset")?;
    Ok(PathBuf::from(home).join(".config/onvif-viewer/cameras.json"))
}

pub fn load() -> Result<Vec<Camera>> {
    let path = catalog_path()?;
    match fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes).context("camera catalog is invalid"),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e).context("cannot read camera catalog"),
    }
}

pub fn add(name: &str, url: &str, user: &str, password: &str) -> Result<Camera> {
    let name = name.trim();
    let user = user.trim();
    if name.is_empty() || user.is_empty() != password.is_empty() {
        bail!("name is required, and username and password must both be set or both be empty")
    }
    let url = normalize_url(url)?;
    let cam = Camera {
        id: Uuid::new_v4().to_string(),
        name: name.into(),
        url,
        user: user.into(),
    };
    let mut cameras = load()?;
    if !password.is_empty() {
        secret("store", &cam.id, Some(password))?;
    }
    cameras.push(cam.clone());
    if let Err(e) = save(&cameras) {
        if !password.is_empty() {
            let _ = secret("clear", &cam.id, None);
        }
        return Err(e);
    }
    Ok(cam)
}

impl Camera {
    pub fn password(&self) -> Result<String> {
        if self.user.is_empty() {
            return Ok(String::new());
        }
        let output = Command::new("secret-tool")
            .args(["lookup", "app", "onvif-viewer", "camera", &self.id])
            .output()
            .context("secret service unavailable")?;
        if !output.status.success() {
            bail!("camera password unavailable")
        }
        String::from_utf8(output.stdout).context("stored password is invalid")
    }

    pub fn remove(&self) -> Result<Option<String>> {
        let mut cameras = load()?;
        let before = cameras.len();
        cameras.retain(|c| c.id != self.id);
        if before == cameras.len() {
            bail!("camera no longer exists")
        }
        save(&cameras)?;
        if !self.user.is_empty() && secret("clear", &self.id, None).is_err() {
            return Ok(Some(format!(
                "Camera removed. Keyring entry {} could not be cleared.",
                self.id
            )));
        }
        Ok(None)
    }
}

fn secret(action: &str, id: &str, password: Option<&str>) -> Result<()> {
    let mut child = if action == "store" {
        Command::new("secret-tool")
            .args([
                "store",
                "--label=ONVIF camera password",
                "app",
                "onvif-viewer",
                "camera",
                id,
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
    } else {
        Command::new("secret-tool")
            .args(["clear", "app", "onvif-viewer", "camera", id])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
    }
    .context("secret service unavailable")?;
    if let Some(password) = password {
        child
            .stdin
            .take()
            .context("cannot pass password to secret service")?
            .write_all(password.as_bytes())
            .context("cannot store camera password")?;
    }
    let status = child.wait().context("secret service failed")?;
    if !status.success() {
        bail!("secret service rejected camera credentials")
    }
    Ok(())
}

fn normalize_url(raw: &str) -> Result<String> {
    let mut url = url::Url::parse(raw.trim()).context("camera URL is invalid")?;
    if !matches!(url.scheme(), "http" | "https" | "rtsp") || url.host_str().is_none() {
        bail!("camera URL must use http, https or rtsp and include a host")
    }
    if !url.username().is_empty() || url.password().is_some() {
        bail!("camera URL must not contain credentials")
    }
    if url.scheme() != "rtsp" && (url.path().is_empty() || url.path() == "/") {
        url.set_path("/onvif/device_service");
    }
    Ok(url.into())
}

fn save(cameras: &[Camera]) -> Result<()> {
    let path = catalog_path()?;
    let dir = path.parent().context("catalog path has no parent")?;
    fs::create_dir_all(dir).context("cannot create camera catalog directory")?;
    let bytes = serde_json::to_vec_pretty(cameras).context("cannot encode camera catalog")?;
    let tmp = dir.join(format!(".cameras-{}.tmp", Uuid::new_v4()));
    let result = (|| -> Result<()> {
        let mut options = fs::OpenOptions::new();
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let mut file = options
            .write(true)
            .create_new(true)
            .open(&tmp)
            .context("cannot create temporary catalog")?;
        file.write_all(&bytes)
            .context("cannot write camera catalog")?;
        file.sync_all().context("cannot sync camera catalog")?;
        fs::rename(&tmp, &path).context("cannot replace camera catalog")?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    #[rstest::rstest]
    fn validates_urls_and_normalizes_device_service() {
        assert_eq!(
            normalize_url("http://192.168.1.5/").unwrap(),
            "http://192.168.1.5/onvif/device_service"
        );
        assert_eq!(
            normalize_url("https://cam.local/onvif/device_service").unwrap(),
            "https://cam.local/onvif/device_service"
        );
        assert_eq!(normalize_url("rtsp://cam/live").unwrap(), "rtsp://cam/live");
        assert!(normalize_url("ftp://cam/").is_err());
        assert!(normalize_url("http://user:pass@cam/").is_err());
    }
}

#[cfg(test)]
#[rstest::rstest]
fn catalog_contains_only_camera_metadata() {
    let camera = Camera {
        id: "1".into(),
        name: "Door".into(),
        url: "rtsp://cam/live".into(),
        user: "admin".into(),
    };
    pretty_assertions::assert_eq!(
        serde_json::to_value(&camera).unwrap(),
        serde_json::json!({"id":"1","name":"Door","url":"rtsp://cam/live","user":"admin"})
    );
}
