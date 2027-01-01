# Development

```sh
cargo fmt --all --check
cargo clippy --workspace --locked --all-targets -- -D warnings
cargo test --workspace --locked
cargo build --locked
tools/verify.sh target/debug/linux-powertoys --gnome
cargo build --release --locked
PT_BINARY=target/release/linux-powertoys tools/check-gnome.sh --login
PT_BINARY=target/release/linux-powertoys tools/check-gnome.sh --span
PT_BINARY=target/release/linux-powertoys tools/check-gnome.sh --span-4k
PT_BINARY=target/release/linux-powertoys tools/check-gnome.sh --span-mirror
```

The [verification guide](verification.md) lists the paths to exercise. The desktop checks use Bash, D-Bus, Xvfb, xclip, xdotool, desktop-file-utils and GNOME settings schemas. The optional Wayland suite uses GNOME Shell 51 and GJS with two virtual monitors. The renderer runs in software. The two spanning checks measure the windows at 5120 × 1440 and 7680 × 2160, then exercise the picker, undo and saved layout. The mirror check uses `gdctl` inside the private session to duplicate one 120 Hz output at 60 Hz while the other remains independent. It also disconnects and restores the mirror while the designer is open and checks the saved layouts. The separate login check installs into a disposable home. It runs GNOME’s media keys service, checks the fallback shortcut, color picker and QR clipboard, then waits for a real one-minute timer notification. It needs `/usr/libexec/gsd-media-keys` and the GNOME desktop portal.

The Rust app, its local libraries and the GNOME companion build together. The QR decoder includes [quirc code under the ISC license](../notices/rqrr-quirc-ISC.txt).
