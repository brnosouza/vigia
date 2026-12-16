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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    secret_id: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub enum Language {
    #[default]
    System,
    English,
    Portuguese,
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub enum Sensitivity {
    Low,
    #[default]
    Medium,
    High,
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct Settings {
    pub language: Language,
    pub light: bool,
    pub motion: bool,
    pub sensitivity: Sensitivity,
}

impl Settings {
    pub fn load() -> Result<Self> {
        match fs::read(catalog_path()?.with_file_name("settings.json")) {
            Ok(bytes) => serde_json::from_slice(&bytes).context("Cannot load settings"),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e).context("Cannot load settings"),
        }
    }

    pub fn save(&self) -> Result<()> {
        write_json(catalog_path()?.with_file_name("settings.json"), self)
            .context("Cannot save settings")
    }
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

pub fn save_camera(
    existing: Option<&Camera>,
    name: &str,
    url: &str,
    user: &str,
    password: &str,
) -> Result<(Camera, Option<&'static str>)> {
    let mut cameras = load()?;
    let mut camera = match existing {
        Some(old) => old.clone(),
        None => Camera {
            id: Uuid::new_v4().to_string(),
            name: String::new(),
            url: normalize_url(url)?,
            user: String::new(),
            secret_id: None,
        },
    };
    camera.edit(name, user, password)?;
    if let Some(old) = existing {
        let slot = cameras
            .iter_mut()
            .find(|c| **c == *old)
            .context("Camera changed. Reopen Vigia and try again.")?;
        *slot = camera.clone();
    } else {
        cameras.push(camera.clone());
    }
    // Stage replacements separately so a failed file write leaves the old password usable.
    if !password.is_empty() {
        secret("store", camera.key(), Some(password))?;
    }
    if let Err(e) = save(&cameras) {
        if !password.is_empty() {
            let _ = secret("clear", camera.key(), None);
        }
        return Err(e);
    }
    let mut warning = None;
    if let Some(old) = existing
        && !old.user.is_empty()
        && (camera.user.is_empty() || old.key() != camera.key())
        && secret("clear", old.key(), None).is_err()
    {
        warning = Some("Camera saved. Could not clear old credentials.");
    }
    Ok((camera, warning))
}

impl Camera {
    fn key(&self) -> &str {
        self.secret_id.as_deref().unwrap_or(&self.id)
    }

    fn edit(&mut self, name: &str, user: &str, password: &str) -> Result<()> {
        let (name, user) = (name.trim(), user.trim());
        if name.is_empty()
            || (user.is_empty() && !password.is_empty())
            || (!user.is_empty() && self.user.is_empty() && password.is_empty())
        {
            bail!("name is required, and username and password must both be set or both be empty")
        }
        if !password.is_empty() && !self.user.is_empty() {
            self.secret_id = Some(Uuid::new_v4().to_string());
        } else if user.is_empty() {
            self.secret_id = None;
        }
        self.name = name.into();
        self.user = user.into();
        Ok(())
    }

    pub fn password(&self) -> Result<String> {
        if self.user.is_empty() {
            return Ok(String::new());
        }
        let output = Command::new("secret-tool")
            .args(["lookup", "app", "onvif-viewer", "camera", self.key()])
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
        if !self.user.is_empty() && secret("clear", self.key(), None).is_err() {
            return Ok(Some(format!(
                "Camera removed. Keyring entry {} could not be cleared.",
                self.key()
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
    write_json(catalog_path()?, cameras)
}

fn write_json(path: PathBuf, value: &(impl Serialize + ?Sized)) -> Result<()> {
    let dir = path.parent().context("catalog path has no parent")?;
    fs::create_dir_all(dir).context("cannot create camera catalog directory")?;
    let bytes = serde_json::to_vec_pretty(value).context("cannot encode camera catalog")?;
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
    #[case("operator", "", true)]
    #[case("operator", "new password", false)]
    fn edit_legacy_camera(#[case] user: &str, #[case] password: &str, #[case] keep_key: bool) {
        let mut camera: Camera = serde_json::from_str(
            r#"{"id":"old","name":"Door","url":"rtsp://cam/live","user":"admin"}"#,
        )
        .unwrap();
        camera.edit(" Hall ", user, password).unwrap();
        assert_eq!(
            (&*camera.name, &*camera.user, &*camera.id, &*camera.url),
            ("Hall", user, "old", "rtsp://cam/live")
        );
        assert_eq!(camera.key() == "old", keep_key);
        assert!(
            !serde_json::to_string(&camera)
                .unwrap()
                .contains("new password")
        );
        camera.edit("Hall", "", "").unwrap();
        assert_eq!(camera.password().unwrap(), "");
        assert!(camera.edit("Hall", "admin", "").is_err());
        assert!(camera.edit("Hall", "", "pass").is_err());
        assert!(camera.edit(" ", "", "").is_err());
    }

    #[rstest::rstest]
    fn settings_round_trip_and_default_missing_fields() {
        let settings: Settings =
            serde_json::from_str(r#"{"language":"Portuguese","motion":true}"#).unwrap();
        assert_eq!(
            settings,
            Settings {
                language: Language::Portuguese,
                motion: true,
                ..Default::default()
            }
        );
        let path = std::env::temp_dir().join(format!("onvif-{}.json", Uuid::new_v4()));
        write_json(path.clone(), &settings).unwrap();
        let saved: Settings = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        fs::remove_file(path).unwrap();
        assert_eq!(saved, settings);
        assert!(serde_json::from_str::<Settings>(r#"{"sensitivity":"unknown"}"#).is_err());
    }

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
        secret_id: None,
    };
    pretty_assertions::assert_eq!(
        serde_json::to_value(&camera).unwrap(),
        serde_json::json!({"id":"1","name":"Door","url":"rtsp://cam/live","user":"admin"})
    );
}
