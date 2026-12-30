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

HyprControl is a unified system control center for managing network, Bluetooth, and battery & power settings in one place.

### Wi-Fi
- Toggle Wi-Fi power on or off with automatic scanning on startup and tab switch (`Ctrl+R` to rescan anytime).
- Clean, deduplicated network list displaying signal strength, frequency band (`2.4G` / `5G` / `6G`), and open vs. protected security indicators.
- One-click connect for open and saved networks, password dialog with show/hide toggle and clipboard paste for secured networks, and quick handoff to the system connection editor for advanced or enterprise configurations.
- Quick actions to disconnect, edit connection settings, or forget saved networks.

### Bluetooth
- Toggle Bluetooth power and discoverability, and scan for nearby devices with an automatic 20-second scan stop.
- Organized device list grouped into **Connected** (with battery level when available), **Paired**, and **Available** devices, plus a toggle to show or hide unnamed devices.
- Built-in pairing dialogs supporting passkey confirmation, pairing authorization, PIN/passkey entry, and code display.
- Switch audio profiles (e.g. A2DP codecs, HSP/HFP, Off) for connected Bluetooth audio devices via WirePlumber (`wpctl`).

### Battery & Power
- Live battery percentage, charging status, estimated remaining time (shown when available), and charge progress bar.
- Battery health overview showing **Health**, **Capacity**, **Cycles**, and **Charge Limit**.
- Performance profile switcher (**Quiet**, **Balanced**, **Performance**) with automatic system backend detection and AC/Battery default profile info when supported.

### Shell & UX
- **Single-instance focus**: launching HyprControl while already open pulls the existing window to your active Hyprland workspace, focuses it, and switches directly to the requested tab.
- **Confirmation dialogs** before destructive actions (**Disconnect**, **Forget**, **Remove**).
- **Floating error toasts** with automatic dismissal and manual close so errors never shift the layout.

## Requirements

- **OS / Display Server**: Linux (`x86_64`), Wayland (Hyprland recommended).
- **Runtime Daemons**: `NetworkManager`, `BlueZ` (`bluetoothd`), `UPower`.
- **Optional Runtime Tools**: `wpctl` (`wireplumber`) for Bluetooth audio profile switching; `asusctl` (`asusd`) or `power-profiles-daemon` for performance profiles; `nm-connection-editor` for editing Wi-Fi connections.
- **Runtime Libraries**: `wayland`, `libxkbcommon`, `fontconfig`, `freetype`.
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
sudo pacman -S pkgconf libxkbcommon wayland fontconfig freetype2

# Debian / Ubuntu
sudo apt-get install pkg-config libxkbcommon-dev libwayland-dev libfontconfig1-dev libfreetype-dev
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
