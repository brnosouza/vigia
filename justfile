build:
    cargo build --locked

run:
    cargo run --locked

release:
    cargo build --locked --release

# Install release binary and app launcher for the current user.
install: release
    #!/bin/sh
    set -eu
    data="${XDG_DATA_HOME:-$HOME/.local/share}"
    bin="$HOME/.local/bin/onvif-viewer"
    install -Dm755 "${CARGO_TARGET_DIR:-target}/release/onvif-viewer" "$bin"
    install -Dm644 assets/onvif-viewer.svg "$data/icons/hicolor/scalable/apps/onvif-viewer.svg"
    desktop-file-install --dir="$data/applications" --set-key=Exec --set-value="\"$bin\"" assets/onvif-viewer.desktop
    if command -v gtk-update-icon-cache >/dev/null; then
        gtk-update-icon-cache -ft "$data/icons/hicolor"
    fi
