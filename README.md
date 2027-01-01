<div align="center">

# HyprControl

**A lightweight, native Linux Wayland/Hyprland system control center built with Rust and GPUI.**

Manage Wi-Fi, Bluetooth, Battery & Power, and Audio in one sharp, minimal, keyboard-friendly window.

[![Check](https://github.com/albugowy15/hyprcontrol/actions/workflows/check.yml/badge.svg)](https://github.com/albugowy15/hyprcontrol/actions/workflows/check.yml)
[![Latest Release](https://img.shields.io/github/v/release/albugowy15/hyprcontrol?label=release)](https://github.com/albugowy15/hyprcontrol/releases)
![Platform: Linux Wayland](https://img.shields.io/badge/platform-Linux%20Wayland-36C692?logo=linux&logoColor=white)
![Built with Rust & GPUI](https://img.shields.io/badge/built%20with-Rust%20%2B%20GPUI-162923?logo=rust&logoColor=white)

[Features](#features) · [Requirements](#requirements) · [Installation](#installation) · [Usage](#usage) · [Shortcuts](#keyboard-shortcuts) · [Waybar & Hyprland](#waybar--hyprland-integration) · [Development](#development)

</div>

https://github.com/user-attachments/assets/e6bf17ab-a91c-4e16-a86e-93b5d5e8b2da

## Features

HyprControl is a unified system control center for managing network, Bluetooth, battery & power, and native PipeWire audio settings in one place.

### Wi-Fi
- Toggle Wi-Fi power on or off with automatic scanning on startup and tab switch (`Ctrl+R` to rescan anytime).
- Clean, deduplicated network list displaying signal strength, frequency band (`2.4G` / `5G` / `6G`), and open vs. protected security indicators.
- One-click connect for open and saved networks, password dialog with show/hide toggle and clipboard paste for secured networks, and quick handoff to the system connection editor for advanced or enterprise configurations.
- Quick actions to disconnect, edit connection settings, or forget saved networks.

### Bluetooth
- Toggle Bluetooth power and discoverability, and scan for nearby devices with an automatic 20-second scan stop.
- Organized device list grouped into **Connected** (with battery level when available), **Paired**, and **Available** devices, plus a toggle to show or hide unnamed devices.
- Built-in pairing dialogs supporting passkey confirmation, pairing authorization, PIN/passkey entry, and code display.
- Switch audio profiles (e.g. A2DP codecs, HSP/HFP, Off) for connected Bluetooth audio devices directly via native PipeWire.

### Battery & Power
- Live battery percentage, charging status, estimated remaining time (shown when available), and charge progress bar.
- Battery health overview showing **Health**, **Capacity**, **Cycles**, and **Charge Limit**.
- Performance profile switcher (**Quiet**, **Balanced**, **Performance**) with automatic system backend detection and AC/Battery default profile info when supported.

### Audio (Native PipeWire)
- Five sub-tabs (**Playback**, **Recording**, **Output**, **Input**, **Profiles**) backed directly by `libpipewire-0.3` with zero `pipewire-pulse` or `pactl` dependency.
- Route active playback and recording applications to any available speaker or microphone device via floating dropdown menus.
- Mark and switch the active default output and input devices with `ACTIVE` highlights and stable ordering.
- Switch audio card profiles (for ALSA and Bluetooth cards, including cards currently set to `Off`) from the **Profiles** sub-tab or the **Profile** button on Output/Input device cards.
- Per-device and per-application `0–150%` volume sliders (with `100%` reference tick, amber boost zone above `100%`, click & drag support) and mute toggles.
- Live peak level visualizer bars scoped strictly to the currently visible Audio sub-tab (torn down automatically when switching away).

### Shell & UX
- **Single-instance focus**: launching HyprControl while already open pulls the existing window to your active Hyprland workspace, focuses it, and switches directly to the requested tab.
- **Settings & Configuration**: persistent TOML configuration (`~/.config/hyprcontrol/config.toml`) with 5 dark/light colorschemes (`default`, `catppuccin`, `tokyonight`, `gruvbox`, `rose-pine`), optional hex overrides, system/dark/light appearance mode, font family picker, and font size scaling.
- **Confirmation dialogs** before destructive actions (**Disconnect**, **Forget**, **Remove**).
- **Floating error toasts** with automatic dismissal and manual close so errors never shift the layout.

## Requirements

### Tested Environment

HyprControl is developed and tested on the following environment:

- **OS**: Arch Linux (`x86_64`, kernel `7.3.11-arch1-2`)
- **Display Server**: Wayland `1.26.0`
- **Compositor**: Hyprland `0.57.2`
- **Toolchain**: Rust / Cargo `1.101.0` (Rust 2024 edition)
- **Font**: `JetBrainsMono Nerd Font` (recommended)

### Runtime Daemons

| Dependency | Minimum Version | Tested Version (Arch Linux) | Purpose |
| --- | --- | --- | --- |
| `NetworkManager` | `>= 1.30` | `1.58.1` | Wi-Fi scanning, connections, and radio toggle |
| `BlueZ` (`bluetoothd`) | `>= 5.50` | `5.88` | Bluetooth adapter, device discovery, and pairing |
| `UPower` | `>= 0.99` | `1.91.6` | Battery telemetry |
| `PipeWire` | `>= 0.3` | `1.6.12` | Native audio control, routing, profiles, and peak metering |
| `WirePlumber` *(recommended)* | `>= 0.5` | `0.5.21` | Session management & persistent default devices/routes |

### Runtime Libraries

| Library | Minimum Version | Tested Version (Arch Linux) |
| --- | --- | --- |
| `wayland` (`wayland-client`) | `>= 1.20` | `1.26.0` |
| `libxkbcommon` | `>= 1.0` | `1.13.3` |
| `fontconfig` | `>= 2.13` | `2.19.0` |
| `freetype2` | `>= 2.10` | `2.15.0` |
| `libpipewire-0.3` | `>= 0.3` | `1.6.12` |

### Build Dependencies (from source)

| Dependency | Minimum Version | Tested Version (Arch Linux) |
| --- | --- | --- |
| `rustc` / `cargo` | `>= 1.85` *(Rust 2024 edition)* | `1.101.0` |
| `pkgconf` / `pkg-config` | `>= 1.8` | `3.0.11` |
| `clang` / `libclang` | `>= 9.0` *(required by `bindgen`)* | `23.1.7` |
| `libpipewire-0.3` headers | `>= 0.3` | `1.6.12` |
| `libspa-0.2` headers | `>= 0.2` | `0.2` |

### Optional Runtime Tools

| Tool | Tested Version (Arch Linux) | Purpose |
| --- | --- | --- |
| `asusctl` (`asusd`) | `6.5.0` | Performance profile switching on ASUS laptops |
| `power-profiles-daemon` | — | Fallback performance profile switching on non-ASUS hardware |
| `nm-connection-editor` | `1.36.0` | Editing advanced/enterprise Wi-Fi connections |

> **Other Linux Distributions**: If you are running Debian/Ubuntu, Fedora, NixOS, openSUSE, or another distribution, make sure **all required runtime daemons and shared libraries** above (plus their `-dev` / `-devel` headers and `libclang` when building from source) are installed at or above the listed minimum versions. If your distribution ships older shared library ABIs than the prebuilt release binary, build HyprControl from source instead.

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
sudo pacman -S pkgconf clang pipewire libxkbcommon wayland fontconfig freetype2

# Debian / Ubuntu
sudo apt-get install pkg-config clang libclang-dev libpipewire-0.3-dev libspa-0.2-dev libxkbcommon-dev libwayland-dev libfontconfig1-dev libfreetype-dev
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
hyprcontrol --tab audio      # opens or switches to Audio tab
hyprcontrol --tab settings   # opens or switches to Settings tab
```

## Settings & Configuration

Configuration is stored at `$XDG_CONFIG_HOME/hyprcontrol/config.toml` (falling back to `~/.config/hyprcontrol/config.toml`). Changes made in the **Settings** tab apply immediately and are saved automatically; manual edits to `config.toml` are loaded on startup.

```toml
colorscheme = "default" # "default" | "catppuccin" | "tokyonight" | "gruvbox" | "rose-pine"
appearance = "system"   # "system" | "dark" | "light"
font_family = "JetBrainsMono Nerd Font"
font_size = 11.0        # clamped to 8.0..=20.0

# Optional custom hex overrides (#RRGGBB or #RRGGBBAA).
# Keys in [colors] apply to both modes; mode-specific tables take precedence.
[colors]
# accent = "#36C692"

[colors.dark]
# bg = "#101010"

[colors.light]
# bg = "#F3F7F5"
```

When `appearance = "system"`, HyprControl follows the desktop dark/light preference reported via `xdg-desktop-portal` and updates live when it changes.

## Keyboard Shortcuts

| Key | Action |
| --- | --- |
| `1` | Switch to Wi-Fi tab |
| `2` | Switch to Bluetooth tab |
| `3` | Switch to Battery tab |
| `4` | Switch to Audio tab |
| `5` | Switch to Settings tab |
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
"wireplumber": {
  "on-click": "hyprcontrol --tab audio"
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
