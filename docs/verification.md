# Verify Linux PowerToys

From the project root, run `cargo test --workspace --locked`, `cargo build --locked` and `tools/verify.sh target/debug/linux-powertoys --gnome`. Run the same checks with the release binary before installing it. For testing prerequisites see the project README. The scripts create and remove a temporary home, display and session bus. Never send test input to the real session. Set `PT_SCREENSHOT_DIR` to an existing empty directory to keep screenshots from the private Wayland session.

`tools/verify.sh <binary> --app-only` runs portable GTK checks on CI. Omit the flag for the installer checks as well. Use `--gnome` to test separate layouts with real windows. Run `PT_BINARY=<binary> tools/check-gnome.sh --span` and repeat with `--span-4k` for the combined desktop. Use `--span-mirror` to check that a third output mirroring the left display shares its zones. Keep the desk open as the test separates and restores the mirror. Check that the saved layouts follow the changes without a manual refresh. The mirror test requires `gdctl` and runs on the disposable session bus. Report which tests ran and any failure. A shell without the companion should still open the layout designer and explain how to enable window controls.

## Feature map

| Surface | Evidence to check |
| --- | --- |
| Installer | An occupied shortcut stays untouched. The menu entry validates. An upgrade keeps a changed binding, refuses modified files and removes only owned files on uninstall. |
| Desk layouts | Two separate work areas. Apply and undo two assignments. Recalling a preset uses app IDs. The app cannot target its own windows. |
| Three across both | Check the three window widths differ by at most one pixel, the center crosses the join and one Undo restores all three. Snap with keys 1 through 3. Restart the app and switch back to the original layouts. |
| Window tools | Snap across monitors, toggle pin both ways, cancel the overlay and confirm the pointer is free. Drag a ruler rectangle and read the size from the clipboard. |
| PowerToys Run | Open from a cold start and with Ctrl+K. Escape returns focus. A 2.5 Gbps conversion copies 312.5 MB/s. |
| File shelf and workshop | Pin twice to return to normal. A duplicate path appears once. Copy a Unicode name, drag to the workshop, export to a fresh directory, compare bytes and confirm the originals remain. |
| Text workbench and compare | Preview a cleaned link without changing its original. Paste different texts, copy the patch and check additions, deletions and context. |
| Screenshot studio | Paste an image, cover text with a solid rectangle and copy. Confirm black pixels on export. Undo the edit, crop and save to a new name. |
| Color and QR | Check hex and contrast, cancel the portal, then pick a color. Create a QR code and decode its exported image locally. |
| Calculator and time | Verify bits versus bytes and a transfer estimate. Test an ambiguous fall-back hour and an invalid spring-forward time. |
| Focus timer and help | Start, pause, resume and reset. Check the countdown and the sleep setting. Open the shortcut guide and switch themes. |

CI opens each GTK page and checks for warnings. Use the manual paths in this table for effects outside the assertions in the scripts and unit tests. Never report interactive checks based on page creation alone.
