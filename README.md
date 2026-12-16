<p align="center">
  <img src="assets/vigia.svg" width="112" height="112" alt="Vigia logo">
</p>

<h1 align="center">Vigia</h1>

<p align="center">
  Live ONVIF and RTSP camera viewer for Linux (Wayland) and macOS
</p>

<p align="center">
  <a href="#install">Install</a> · <a href="#connect-your-first-camera">Quick start</a> ·
  <a href="#controls">Controls</a> · <a href="#troubleshooting">Troubleshooting</a>
</p>

Discover cameras on your local network, open a live feed, and highlight motion as you watch. Vigia uses Rust and GPUI for the desktop app and FFmpeg for video playback.

| Connection | Use it when | Controls |
| --- | --- | --- |
| ONVIF | You want LAN discovery or camera movement | Camera PTZ where supported, plus digital pan and zoom |
| Direct RTSP | You already know the stream URL | Digital pan and zoom only |

## Install

Install [stable Rust and Cargo](https://rustup.rs/) and Git. Clone the repository, then follow the steps for your platform.

```sh
git clone https://github.com/brnosouza/vigia.git
cd vigia
```

### Linux (Wayland)

Use a Wayland session with a Vulkan-capable graphics driver. Password-protected cameras require a running Secret Service keyring and `secret-tool`.

On Fedora, install the build and desktop dependencies, then run `just install` as your desktop user.

```sh
sudo dnf install gcc clang pkgconf-pkg-config fontconfig-devel wayland-devel libxkbcommon-devel vulkan-loader \
  libavformat-free-devel libavcodec-free-devel libavutil-free-devel libswscale-free-devel \
  libsecret just desktop-file-utils
just install
```

Launch **Vigia** from the app menu or run `~/.local/bin/vigia`. The launcher and icon live under `$XDG_DATA_HOME` (default `~/.local/share`).

### macOS

Install [Homebrew](https://brew.sh/) and Xcode Command Line Tools. Build on the Mac where you plan to run Vigia. By default, the locally signed app links to the installed FFmpeg libraries.

```sh
brew install ffmpeg pkg-config just
just install
open ~/Applications/Vigia.app
```

Allow local network access when prompted. Vigia uses Metal for rendering and Keychain for passwords.

### Optional static FFmpeg

By default, Vigia links to system FFmpeg shared libraries. Enable `static-ffmpeg` to fetch FFmpeg from GitHub, compile it from source and link it into Vigia. The first build needs network access, Make and a C toolchain. Install NASM on x86-64. Other system libraries may still be linked dynamically.

```sh
just release static
# Equivalent Cargo command
cargo build --locked --release --features static-ffmpeg
```

Use `just install static` for installation and updates. For development, use `just build static` or `just run static`. Review [FFmpeg licensing](https://ffmpeg.org/legal.html) before distributing builds.

### Run without installing or update

With dependencies installed, run `cargo run --locked` from the repository root to try Vigia without installing a launcher. To update an installed copy, pull the latest changes and rerun `just install`.

## Connect your first camera

1. Select **Add camera** and give the camera a name.
2. Choose **Discover on LAN** and select your device, or enter an address manually. For ONVIF, try `http://192.168.1.20/onvif/device_service`. For RTSP, use the camera's stream path, for example `rtsp://192.168.1.20:554/stream1`. Replace the example IP and path with your camera's values.
3. Verify the host before entering credentials. Use the username and password fields. Keep secrets out of URLs. Leave both fields empty for anonymous access.
4. Save the camera, then select **Open feed**. ONVIF connections use WS-Security PasswordDigest and the first Media1 profile.

## Controls

| Action | How |
| --- | --- |
| Move the camera | Select **Camera PTZ** on supported devices. Use the arrow pad or keyboard arrows to pan and tilt. |
| Zoom | Scroll over the video or use the zoom buttons. |
| Inspect part of the image | Select **Digital**, zoom in, then use the arrows to pan without moving the camera. |
| Highlight movement | Enable motion detection in the feed. Vigia analyzes the full frame locally, even when digitally zoomed. |

Open **Settings** from the camera grid to choose the theme, language, motion sensitivity, and whether detection starts when you open a feed. The in-feed toggle applies only to that session. **Restore defaults** resets the form. Select **Save settings** to apply changes.

## Saved cameras and privacy

**Edit** changes the local name or saved login. Leave the password blank to keep it, or clear both login fields for anonymous access. **Remove** deletes the local entry after confirmation. These actions leave the camera's own configuration unchanged.

Passwords go to the desktop keyring. Vigia saves camera metadata in `cameras.json` and preferences in `settings.json`.

- **Linux** — `$XDG_CONFIG_HOME/vigia` (default `~/.config/vigia`)
- **macOS** — `~/Library/Application Support/Vigia`

## Troubleshooting

| Symptom | What to check |
| --- | --- |
| Discovery finds nothing | Check ONVIF is enabled and IPv4 multicast on UDP port 3702 can reach the camera. Try the device URL manually. |
| ONVIF connects but the stream fails | Advertised services and streams must use the device host. Check the first Media1 profile or try a direct RTSP URL. |
| Video won't decode | Confirm the installed FFmpeg shared libraries support the camera's codec. |
| Motion alerts fire too often | Camera movement and lighting changes can trigger alerts. Lower sensitivity in **Settings**. |

## Development


```sh
cargo fmt --all --check
ccargo nextest run --workspace
```

Install the runner with `cargo install cargo-nextest --locked` if needed. For faster iteration, target a crate with `cargo nextest run -p video`, `-p catalog`, `-p onvif`, or `-p vigia`.

### Language

Choose English or Brazilian Portuguese in Settings to override the system language. System mode uses `sys_locale` to detect the system language. Portuguese locales use Brazilian Portuguese. Other locales use English. Add translations in `crates/viewer/locales/` and register the locale in `language()`.

## License

[Apache License 2.0](LICENSE)
