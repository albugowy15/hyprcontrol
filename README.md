<div align="center">

# HyprControl

**A lightweight, native Linux Wayland/Hyprland system control center built with Rust and GPUI.**

Manage Wi-Fi, Bluetooth, and Battery & Power in one sharp, minimal, keyboard-friendly window.

[![Check](https://github.com/albugowy15/hyprcontrol/actions/workflows/check.yml/badge.svg)](https://github.com/albugowy15/hyprcontrol/actions/workflows/check.yml)
[![Latest Release](https://img.shields.io/github/v/release/albugowy15/hyprcontrol?label=release)](https://github.com/albugowy15/hyprcontrol/releases)
![Platform: Linux Wayland](https://img.shields.io/badge/platform-Linux%20Wayland-36C692?logo=linux&logoColor=white)
![Built with Rust & GPUI](https://img.shields.io/badge/built%20with-Rust%20%2B%20GPUI-162923?logo=rust&logoColor=white)

[Features](#features) · [Requirements](#requirements) · [Installation](#installation) · [Usage](#usage) · [Shortcuts](#keyboard-shortcuts) · [Waybar & Hyprland](#waybar--hyprland-integration) · [Development](#development)

</div>

## Features

HyprControl replaces `nm-applet` and `blueman-manager` in a single unified UI while keeping `nm-connection-editor` accessible on demand, and adds a Battery & Power panel.

### Wi-Fi (`NetworkManager`)
- Power toggle and automatic background scanning on startup and tab switch (`Ctrl+R` for manual rescan; rate-limit cooldown errors are suppressed silently).
- Deduplicated access point list with 4-level signal icons, band badges (`2.4G` / `5G` / `6G`), and unified security badges (`OPEN` muted / protected amber with lock icon).
- Active connection card with **`[ Disconnect | ••• ]`** split button (floating **Edit** dropdown launching `nm-connection-editor`).
- Network rows with **`[ Connect | ••• ]`** split button (**Edit** always shown; **Forget** shown only on saved networks).
- Centered password dialog for new WPA2/WPA3 networks (with show/hide toggle and `Ctrl+V` paste) and `nm-connection-editor` handoff for `WPA-EAP` enterprise networks.

### Bluetooth (`BlueZ`)
- Adapter power toggle, discoverable toggle, and **Scan / Stop Scan** with 20-second auto-stop countdown.
- Grouped device list: **Connected** (with battery % badge when reported), **Paired**, and **Available** (with **Show unnamed** BLE beacon toggle).
- Integrated `BlueZ` pairing agent with centered modals for passkey confirmation, authorization, PIN/passkey input, and display-only prompts.

### Battery & Power (`UPower` / sysfs + `asusctl` / `power-profiles-daemon`)
- Current battery percentage, status badge (`Charging`, `Discharging`, `Full`), **Remaining Time** (automatically hidden when unavailable), and progress bar.
- 4-card telemetry grid: **HEALTH**, **CAPACITY**, **CYCLES**, and **CHARGE LIMIT**.
- Performance profile switcher probing `asusctl` first and automatically falling back to `power-profiles-daemon` over System D-Bus (displaying AC/Battery defaults when reported by `asusctl`).

### Shell & UX
- **Single-instance IPC**: invoking `hyprcontrol --tab ...` while already running pulls the existing window to the active Hyprland workspace, focuses it, and switches tabs over `$XDG_RUNTIME_DIR/hyprcontrol.sock`.
- **Confirmation dialogs** for all destructive actions (**Disconnect**, **Forget**, **Remove**).
- **Floating error toasts** (auto-dismiss after 5 seconds, manual close `×`, deduplicated, max 3 visible).

## Requirements

- **OS / Display Server**: Linux (`x86_64`), Wayland (Hyprland recommended).
- **Runtime Daemons**: `NetworkManager`, `BlueZ` (`bluetoothd`), `UPower`.
- **Optional Runtime Tools**: `asusctl` (`asusd`) or `power-profiles-daemon` for performance profiles; `nm-connection-editor` for editing Wi-Fi connections.
- **Runtime Libraries**: `wayland`, `libxkbcommon`, `libdbus-1`, `fontconfig`, `freetype`.
- **Font**: `JetBrainsMono Nerd Font` (recommended).

## Installation

### Quick Install (`install.sh`)

Install the latest release binary (`~/.local/bin/hyprcontrol`) and desktop entry (`~/.local/share/applications/hyprcontrol.desktop`) with SHA-256 verification:

```sh
curl --proto '=https' --tlsv1.2 -sSf \
  https://raw.githubusercontent.com/albugowy15/hyprcontrol/main/install.sh | sh
```

Install a specific release tag (both `1.0.0` and `v1.0.0` are accepted):

```sh
curl --proto '=https' --tlsv1.2 -sSf \
  https://raw.githubusercontent.com/albugowy15/hyprcontrol/main/install.sh | sh -s -- 1.0.0
```

#### Installer Options

| Option | Description |
| --- | --- |
| `--version <VER>` | Release tag to install (default: `latest`) |
| `--install-dir <DIR>` | Directory for the `hyprcontrol` binary (default: `$XDG_BIN_HOME` or `~/.local/bin`) |
| `--data-home <DIR>` | Directory for desktop launcher & icon (default: `$XDG_DATA_HOME` or `~/.local/share`) |
| `--no-desktop` | Skip installing the `.desktop` launcher and icon |
| `--no-color` | Disable colored terminal output |
| `-q, --quiet` | Suppress progress and informational output |
| `-h, --help` | Show help message and exit |

Environment overrides: `HYPRCONTROL_VERSION`, `HYPRCONTROL_INSTALL_DIR`, `HYPRCONTROL_DATA_HOME`, `NO_COLOR`.

### Build from Source

Install build dependencies first:

```sh
# Arch Linux
sudo pacman -S pkgconf dbus libxkbcommon wayland fontconfig freetype2

# Debian / Ubuntu
sudo apt-get install pkg-config libdbus-1-dev libxkbcommon-dev libwayland-dev libfontconfig1-dev libfreetype-dev
```

Then build and install with Cargo (Rust 2024 edition):

```sh
git clone https://github.com/albugowy15/hyprcontrol.git
cd hyprcontrol
cargo install --path . --locked
```

## Usage

```sh
hyprcontrol                  # opens on Wi-Fi tab
hyprcontrol --tab wifi       # opens or switches to Wi-Fi tab
hyprcontrol --tab bluetooth  # opens or switches to Bluetooth tab
hyprcontrol --tab battery    # opens or switches to Battery & Power tab
```

## Keyboard Shortcuts

| Key | Action |
| --- | --- |
| `1` | Switch to Wi-Fi tab |
| `2` | Switch to Bluetooth tab |
| `3` | Switch to Battery tab |
| `Ctrl+R` | Rescan / refresh active tab |
| `Esc` | Dismiss open modal/dropdown, or close window |
| `Ctrl+Q` | Quit HyprControl |

## Waybar & Hyprland Integration

### Waybar (`~/.config/waybar/config.jsonc`)

```jsonc
"network": {
  "on-click": "hyprcontrol --tab wifi",
  "on-click-right": "nm-connection-editor"
},
"bluetooth": {
  "on-click": "hyprcontrol --tab bluetooth"
},
"battery": {
  "on-click": "hyprcontrol --tab battery"
},
"custom/asus-profile": {
  "on-click": "asusctl profile next",
  "on-click-right": "hyprcontrol --tab battery"
}
```

### Hyprland (`~/.config/hypr/hyprland.lua` / `hyprland.conf`)

Add `hyprcontrol` to your floating window rule (its Wayland `app_id` is `hyprcontrol`):

```conf
windowrulev2 = float, class:^(hyprcontrol)$
windowrulev2 = center, class:^(hyprcontrol)$
```

## Development

Run the exact same checks enforced by [`.github/workflows/check.yml`](.github/workflows/check.yml):

```sh
cargo fmt --all -- --check
cargo clippy --all-targets --all-features --locked -- -D warnings
cargo clippy --all-targets -- -D clippy::perf
cargo test --all-targets --locked
cargo test --doc --locked
cargo build --release --locked
```
