# Vigia

ONVIF camera viewer for Linux (Wayland) and macOS. Built with Rust and GPUI. Playback uses `ffmpeg-next` and requires local FFmpeg shared libraries with support for your camera's codec.

## Linux

Requires a Wayland session, a compatible graphics driver, and Secret Service with `secret-tool` for password-protected cameras.

Fedora build dependencies

```sh
sudo dnf install gcc clang pkgconf-pkg-config fontconfig-devel wayland-devel libxkbcommon-devel vulkan-loader \
  libavformat-free-devel libavcodec-free-devel libavutil-free-devel libswscale-free-devel
```

## macOS

Install current stable Rust and Xcode command-line tools. Then install the native libraries and build with Homebrew dependencies.

```sh
brew install ffmpeg pkg-config just
just install
open ~/Applications/Vigia.app
```

The app uses Metal, Keychain and native window controls. Allow local network access when prompted. The locally signed bundle depends on the Mac's installed FFmpeg libraries. Build on the Mac where you will run it.

## Usage

Run `cargo run` from the workspace or open the installed app.

1. Select **Add camera**. Use **Discover on LAN** to find ONVIF devices via IPv4 multicast on UDP port 3702, or enter a device URL such as `http://192.168.1.20/onvif/device_service` or a direct `rtsp://` stream.
2. Enter a name and credentials. Leave both credential fields empty for anonymous cameras. Verify the device address before entering credentials.
3. Save and select **Open feed**. ONVIF uses WS-Security PasswordDigest and the first Media1 profile. Advertised services and streams must match the device host.
4. Use the arrow pad or keyboard arrows to pan and tilt. Scroll over video or press the zoom buttons to adjust zoom. Choose **Camera PTZ** or **Digital** on supported cameras. Digital pan requires zooming in first. Direct RTSP uses digital controls only.
5. Enable motion detection to highlight changes while watching. Detection runs locally on the full frame. Camera movement and lighting changes can trigger alerts.
6. Select **Edit** to rename a camera or change its saved login. Leave the password blank to keep it, or clear both username and password for anonymous access. These changes affect Vigia only.

Vigia stores camera metadata in `cameras.json` and preferences in `settings.json`. Linux uses `$XDG_CONFIG_HOME/vigia` (default `~/.config/vigia`). macOS uses `~/Library/Application Support/Vigia`. Keep secrets out of URLs. Passwords go into the desktop keyring. **Remove** deletes the local entry after confirmation.

## Checks

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo nextest run --workspace
```

Install the runner with `cargo install cargo-nextest --locked` if needed. For faster iteration, target a crate with `cargo nextest run -p video`, `-p catalog`, `-p onvif`, or `-p vigia`.

## Language

The viewer follows `LC_ALL`, then `LC_MESSAGES`, then `LANG`. Portuguese locales use Brazilian Portuguese. Other locales use English. Run `LC_ALL=pt_BR.UTF-8 just run` or `LC_ALL=C just run` to override. Add translations in `crates/viewer/locales/` and register the locale in `language()`.

## Linux desktop installation

Install `just` and `desktop-file-utils`, then run `just install` as your desktop user. It builds the release binary, installs it in `~/.local/bin`, and adds Vigia to the desktop app menu. The launcher and SVG icon use `$XDG_DATA_HOME` (default `~/.local/share`). Run the same command again to update.

## Settings

Open **Settings** from the camera grid to choose language, light or dark theme, motion detection on opening a feed, and motion sensitivity. **Save settings** writes `settings.json`. **Restore defaults** resets the form until you save. The in-feed motion toggle affects only the current session.
