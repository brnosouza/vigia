build mode="dynamic": (_cargo "build" mode)

run mode="dynamic": (_cargo "run" mode)

release mode="dynamic": (_cargo "build --release" mode)

_cargo command mode:
    cargo {{command}} --locked {{if mode == "static" { "--features static-ffmpeg" } else if mode == "dynamic" { "" } else { error("Expected static or dynamic") }}}

# Install release binary and app launcher for the current user.
[linux]
install mode="dynamic": (release mode)
    #!/bin/sh
    set -eu
    data="${XDG_DATA_HOME:-$HOME/.local/share}"
    bin="$HOME/.local/bin/vigia"
    install -Dm755 "${CARGO_TARGET_DIR:-target}/release/vigia" "$bin"
    install -Dm644 assets/vigia.svg "$data/icons/hicolor/scalable/apps/vigia.svg"
    desktop-file-install --dir="$data/applications" --set-key=Exec --set-value="\"$bin\"" assets/vigia.desktop
    if command -v gtk-update-icon-cache >/dev/null; then
        gtk-update-icon-cache -ft "$data/icons/hicolor"
    fi

# Install an ad-hoc signed application for the current Mac user.
[macos]
install mode="dynamic": (release mode)
    #!/bin/sh
    set -eu
    app="$HOME/Applications/Vigia.app"
    mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
    install -m755 "${CARGO_TARGET_DIR:-target}/release/vigia" "$app/Contents/MacOS/vigia"
    install -m644 assets/Info.plist "$app/Contents/Info.plist"
    install -m644 assets/Vigia.icns "$app/Contents/Resources/Vigia.icns"
    codesign --force --sign - "$app"
    codesign --verify --strict "$app"
