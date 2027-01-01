# Linux PowerToys

An independent native GTK desktop toolkit for GNOME (not affiliated with Microsoft PowerToys). Arrange windows, share keyboard, mouse and USB peripherals, manage files, inspect disk usage, extract text, and simplify everyday desktop tasks.

[Install](#install-for-your-account) · [Feature gallery](#feature-gallery) · [Quick start](#start-here) · [Tool reference](#tool-reference)

## Feature gallery

Screenshots from Linux PowerToys running in isolated desktops with sample files and data. Click any image to open it at full size.

### Workspace and desktop

| Desk layouts | Mouse without Borders |
| --- | --- |
| [![Two-display layout editor](docs/desk.png)](docs/desk.png) | [![Mouse without Borders pairing setup](docs/screenshots/mouse-without-borders.png)](docs/screenshots/mouse-without-borders.png) |
| Arrange windows across displays. [More layout examples](docs/desk-layouts.md#layout-examples). | Prepare a peer session, choose an edge and verify both identities. [Pairing controls](docs/screenshots/mouse-pairing.png). |

| USB over IP | Power Display |
| --- | --- |
| [![USB over IP sharing a virtual serial peripheral](docs/screenshots/usb-over-ip.png)](docs/screenshots/usb-over-ip.png) | [![Power Display monitor information](docs/screenshots/power-display.png)](docs/screenshots/power-display.png) |
| Share and attach selected USB peripherals over a trusted, restricted network. [USB/IP setup](docs/usb-over-ip.md). | Inspect display topology and supported brightness controls. |

| Light Switch |
| --- |
| [![Light Switch appearance and schedule](docs/screenshots/light-switch.png)](docs/screenshots/light-switch.png) |
| Switch appearance or schedule light and dark modes. |

| Awake | Focus timer |
| --- | --- |
| [![Awake duration and display controls](docs/screenshots/awake.png)](docs/screenshots/awake.png) | [![Focus timer counting down](docs/screenshots/focus-timer.png)](docs/screenshots/focus-timer.png) |
| Request a temporary wake session. | Set a work interval or break. |

| PowerToys Run | Shortcut Guide |
| --- | --- |
| [![PowerToys Run unit conversion](docs/screenshots/powertoys-run.png)](docs/screenshots/powertoys-run.png) | [![Searchable shortcut guide](docs/screenshots/shortcut-guide.png)](docs/screenshots/shortcut-guide.png) |
| Search, calculate, launch and preview clipboard tools. [JSON preview](docs/quick-format.png). | Find actual shortcut assignments and app bindings. |

### Files and storage

| PowerRename | File Locksmith |
| --- | --- |
| [![Batch rename before and after](docs/screenshots/power-rename.png)](docs/screenshots/power-rename.png) | [![Synthetic open file and held kernel lock](docs/screenshots/file-locksmith.png)](docs/screenshots/file-locksmith.png) |
| Preview batch name changes before applying them. | Inspect open handles and visible kernel locks. |

| Disk usage | Cleanup review |
| --- | --- |
| [![Folder sizes and visual bars](docs/screenshots/disk-usage.png)](docs/screenshots/disk-usage.png) | [![Old sample files awaiting review](docs/screenshots/cleanup-review.png)](docs/screenshots/cleanup-review.png) |
| Find which folders are consuming storage. | Select candidates for recoverable Trash, not permanent deletion. |

| File shelf | Calculator |
| --- | --- |
| [![Floating shelf of sample files](docs/screenshots/file-shelf.png)](docs/screenshots/file-shelf.png) | [![Unit conversion and transfer time](docs/screenshots/calculator.png)](docs/screenshots/calculator.png) |
| Collect and drag a set of files together. | Calculate conversions and transfer times. |

### Screenshots, text and sharing

| Screenshot studio | ZoomIt |
| --- | --- |
| [![Screenshot with opaque redaction and color palette](docs/screenshots/screenshot-studio.png)](docs/screenshots/screenshot-studio.png) | [![Presentation image with red ink annotation](docs/screenshots/zoomit.png)](docs/screenshots/zoomit.png) |
| Crop, redact, resize, frame and inspect colors. | Magnify and annotate a static image. |

| Text extractor | Color picker |
| --- | --- |
| [![Local OCR extraction results](docs/screenshots/text-extractor.png)](docs/screenshots/text-extractor.png) | [![Foreground and background with contrast ratio](docs/screenshots/color-picker.png)](docs/screenshots/color-picker.png) |
| Extract editable text from an image. | Sample colors and inspect contrast. |

| Text workbench | Text compare |
| --- | --- |
| [![JSON before and after formatting](docs/screenshots/text-workbench.png)](docs/screenshots/text-workbench.png) | [![Configuration diff with additions and removals](docs/screenshots/text-compare.png)](docs/screenshots/text-compare.png) |
| Clean links and transform text. | Inspect changes and copy a unified diff. |

| QR transfer | Time translator |
| --- | --- |
| [![Generated QR code for an example URL](docs/screenshots/qr-transfer.png)](docs/screenshots/qr-transfer.png) | [![Timestamp conversions](docs/screenshots/time-translator.png)](docs/screenshots/time-translator.png) |
| Generate or scan QR codes locally. | Convert timestamps, time zones and Unix epochs. |

## Start here

Open Linux PowerToys from Applications. Press `Ctrl+Alt+Space` anywhere to open PowerToys Run. If another app owns that shortcut, the installer tries `Super+Alt+Space`. Use `Ctrl+,` to see the assigned shortcut and `Ctrl+K` to open Run inside the app. Use the arrow keys and Enter to choose a result. Escape closes the launcher.

| Try this in Run | What happens |
| --- | --- |
| `2.5 Gbps to MB/s` | Shows 312.5 MB/s. Enter copies it. |
| `>files` | Finds installed apps by name. |
| `/project` | Looks for matching project folders directly under `~/PersonalProjects` (create it if you use this feature). |
| `:clean` | Previews a clipboard link without common tracking tags. |
| `:format json` | Formats the clipboard for inspection. Ctrl+Enter copies the result. |
| `shelf` | Opens a floating collection of files. |

## Arrange the desktop

Select a display, choose a layout and set the split and gap. Edit zones lets you split a zone into rows or columns, drag a divider or merge neighbors that share a full edge. Use up to nine zones per display. Use zones returns to the preview. Save layout updates the keyboard picker when the GNOME companion is active. Apply layout moves only the windows you assigned.

For a wide screen using two inputs, choose Three across both. The center zone straddles the join. The columns share the usable height and divide the width equally, allowing for the gap and a pixel of rounding. Set Gap in px to 0 for an edge-to-edge layout. Save layout, focus a window and press `Super+Alt+Z` followed by 1, 2 or 3.

Desk layouts adapt to resolution changes and mirrored inputs. Save app presets and recall them after opening your apps; see [display changes and presets](docs/desk-layouts.md).

Open the searchable Shortcut Guide inside Linux PowerToys or with `linux-powertoys guide`. The GNOME companion attempts `Super+Alt+K`; you can also assign your own shortcut to the guide command in GNOME Keyboard Settings. The guide reports actual companion bindings.

See the [keyboard shortcuts](docs/desk-layouts.md#keyboard-shortcuts) for the layout picker, pinning, undo, mouse highlighting, rectangle measurement and file shelf.

## Tool reference

| Tool | Use |
| --- | --- |
| File shelf | Drop up to 100 items from different folders, then drag them out as a set or copy their paths. The shelf holds references until closed. |
| File workshop | PowerRename previews names, literal or regular-expression replacements, case changes and numbering. Export copies to a new folder, or explicitly rename originals in a single non-shared directory with no overwrite, a private journal and in-session undo. Find duplicates with SHA-256 followed by a byte comparison. |
| Screenshot studio | Paste, open or drop a PNG, JPEG or static WebP. Crop, cover details with opaque black, resize, frame and copy a flattened image or save a new PNG. Select a palette swatch to copy its hex code. |
| Color picker | Sample a pixel through the desktop portal, enter hex values and check foreground and background contrast. |
| QR transfer | Turn up to 1,024 bytes of text into a QR image or read a code from an image. Inspect the text before opening any link. |
| Text workbench | Strip tracking parameters, unwrap redirects, change case, format JSON, sort lines or remove duplicates. Use result chains operations. |
| Text compare | Paste two versions, inspect additions and deletions and copy a unified patch with optional context. |
| Calculator | Evaluate expressions, convert units and estimate transfer duration at a chosen percentage of link speed. |
| Time translator | Convert log timestamps and Unix times to local time, UTC and an IANA zone. Supply an offset when a clock time occurs twice. |
| Text extractor | Choose or paste an image, or request an interactive desktop screenshot, and extract editable text locally with optional Tesseract OCR and language packs. Review before copying. |
| File Locksmith | Inspect visible open file or folder handles and kernel locks, without stopping processes. Inaccessible processes and scan limits are reported; this is not a definitive lock check. |
| Cleanup review | Filter immediate files in a non-hidden home folder by minimum size and age. Individually check candidates, confirm, and use recoverable desktop Trash only. Changed files and unsafe selections are refused. |
| Disk usage | Scan a selected local directory, compare allocated and logical sizes, and drill into large folders. Read-only and cancellable; links and nested mounts are skipped. |
| ZoomIt | Magnify a selected image or interactive screenshot, pan with scrollbars, draw red ink, undo or clear annotations, and end the presentation. Static image only; no continuous screen capture. |
| Mouse without Borders | Pair two local X11 computers with verified per-session certificate fingerprints and optional distribution Deskflow 1.27.0. Edge switching, local return shortcut and timed stop; experimental Wayland uses a separately built nonpersistent portal backend. |
| USB over IP | Share and import selected Linux USB peripherals through the native USB/IP kernel drivers. Explicit administrator authorization, trusted restricted peers and kernel readback; no auto-export or daemon startup. |
| Power Display | Inspect monitor topology and refresh rates. Change or restore brightness only when the GNOME compositor advertises an active backlight and verifies readback. External DDC/CI is not yet supported. |
| Light Switch | Set GNOME light, dark or default appearance and opt into a daily schedule while the app is open. Stop and restore the prior preference without overriding a newer external change. |
| Awake | Request temporary suspend prevention, optionally keeping the display awake. Stop the request or close the app to release it. |
| Focus timer | Set 1 to 180 minutes. Keep the main window open or minimized. Optionally request suspend prevention and a notification. Pausing or ending the timer releases the request. |

In GNOME Files, right-click a local selection and open Scripts to send items to the file shelf or workshop. The command line also accepts paths.

```sh
linux-powertoys shelf ~/Pictures/screenshot.png ~/Documents/notes.txt
linux-powertoys files ./*.pdf
linux-powertoys --help
```

Clipboard tools read on request. The app keeps no clipboard history. The desk stores preferences and app IDs under `~/.config/linux-powertoys/`. Window titles stay in memory. Images are limited to 32 MiB, 8,192 pixels per edge and 16,777,216 pixels in total. Text transformations accept 1 MiB of UTF-8. Comparison accepts 256 KiB and 5,000 lines per side.

## Install for your account

Use a GNOME desktop with GTK 4.12 or later. The window controls use a GNOME Shell 51 companion. Run the installer as your desktop user. With a compiled binary, start at the install command. To build from source use Rust 1.98 or later, pkg-config, a linker and GTK development files. On Ubuntu the development packages are `build-essential pkg-config libgtk-4-dev`.

```sh
cargo build --release --locked
./target/release/linux-powertoys install
~/.local/bin/linux-powertoys doctor
~/.local/bin/linux-powertoys
```

See [installation and upgrades](docs/install.md) for companion status, occupied shortcuts, upgrade and uninstall behavior.

Mouse without Borders requires the separately installed distribution packages Deskflow 1.27.0 and OpenSSL on both X11 computers. Prepare a fresh identity on each, compare public fingerprints, enter private IPv4 addresses and distinct names, choose controller/receiver and start both. Keep the page open and visible; Stop, hiding the page, closing the app, timeout, lock or an unavailable login session ends the session. Clipboard transfer is disabled, but the backend may clear the receiving clipboard. This is not a background service. Stock Deskflow requests persistent portal grants and clipboard access on Wayland. The experimental Wayland option instead requires the separately built session-only backend and normal compositor approval. Portal scope and denial behavior are tested with a mock portal. Two isolated Ubuntu 26.10 GNOME 51 Wayland guests also passed actual edge activation, remote keyboard input and mouse click, local return and receiver lock/stop tests. Other compositors and physical hardware remain experimental. See [details](docs/mouse-sharing-design.md) and [optional backend build instructions](contrib/deskflow-session-only/README.md).

USB over IP requires distribution USB/IP tools, matching kernel modules and a sender with an administrator-configured restricted listener. USB/IP is not encrypted or authenticated by itself. See [USB over IP setup and verification](docs/usb-over-ip.md).

Text extractor uses the optional distribution-provided Tesseract OCR package (for Debian/Ubuntu: `tesseract-ocr tesseract-ocr-eng`). Install additional language packs as needed. It processes images locally and accepts codes such as `eng+spa`. Capture screen opens the desktop screenshot portal (version 2 or newer); the desktop decides whether area selection is available. No screenshot is requested on startup.

In-place renames are atomic per file, not per batch. Existing names, shared writable folders and selected hard-link aliases are refused. Undo is available during the same session; private intent journals under `~/.config/linux-powertoys/rename-journals/` support manual recovery after an interruption. Trash is recoverable and does not immediately free disk space.

## Development

See the [utility roadmap](docs/utility-roadmap.md) for planned additions and platform validation.

See the [development guide](docs/development.md) for builds, tests and the isolated GNOME verification suite. The QR decoder includes [quirc code under the ISC license](notices/rqrr-quirc-ISC.txt).
