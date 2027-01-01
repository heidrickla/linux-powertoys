# Utility expansion

The goal is a single native Rust/GTK suite, with discoverable tools in the sidebar,
PowerToys Run, and documented keyboard shortcuts. Existing tools stay available.
Support GNOME/Wayland first; isolate compositor-specific code behind capability
checks, and test X11 and KDE where the same interface is available. Unsupported
features must explain why rather than silently succeeding.

| Requested utility | Existing coverage | Target behavior |
| --- | --- | --- |
| USB over IP | Native Linux USB/IP host/receiver, explicit device bind/unbind, private IPv4 catalog, attach/detach with actual kernel readback; tested with a virtual FTDI serial device | Expand device compatibility after real device testing; retain explicit authorization, protected-class guards, restricted listener and no automatic daemon or exposure. |
| Mouse without borders | Explicit X11 pairing and supervised Deskflow 1.27.0 session; experimental Wayland session-only backend passed portal-denial and real GNOME 51 guest keyboard, mouse click, return and lock tests | Share keyboard and mouse among explicitly paired nearby computers, with edge switching, visible connection state, local stop shortcut, and opt-in clipboard. Use authenticated, encrypted sessions and compositor-approved input capture/remote-desktop APIs; never capture input outside an active visible session. Start with two Linux peers; consider interoperability only after protocol and consent tests. |
| Text extractor | Local OCR from selected/pasted image or explicit interactive desktop screenshot | Local OCR from a selected region or image, searchable language packs, editable text and explicit Copy. No cloud upload. Use compositor screenshot consent and an optional offline OCR backend. |
| PowerRename (including the repeated Power Rename request) | File workshop copy/export previews, regex, in-place rename, journal and in-session undo | Preserve the existing copy mode; add regex and safe in-place renaming, conflict detection, before/after preview, transaction journal and validated undo; no overwrite of existing files. |
| Awake | Focus timer and standalone Awake (session-scoped) | Standalone time-limited or manual wake session, optional display-idle inhibition, visible status, and release on stop or app close. No permanent system power policy changes. |
| File Locksmith | Exact-object visible open-handle and kernel-lock scan | Inspect processes holding selected files or directory entries, state inaccessible scopes and distinguish open handles from advisory locks. Local read-only process information first, no killing processes or privilege escalation. |
| Light Switch | App-local theme plus explicit GNOME appearance and in-app daily schedule | Desktop appearance preferences, manual mode or a scheduled light/dark transition, with user-controlled activation and restoration. Handle missing desktop schemas gracefully. |
| Power Display | Desk layout, GDK topology and GNOME-advertised backlight with readback; DDC not verified | Read display identity, mode, refresh, brightness support; user-driven brightness/control using supported compositor or monitor interfaces; capability checks, bounds, confirmed readback and revert for risky mode changes. |
| Shortcut Guide | Searchable guide page and standalone overlay; companion shortcut | Searchable reference plus a desktop overlay opened by a configurable shortcut. Reflect actual configured bindings and separate application shortcuts from compositor shortcuts. |
| ZoomIt | Static captured-image magnification, scroll panning, bounded drawing, undo/clear/end | Compositor-supported screen zoom or captured-image presentation magnification, pan, drawing and annotation, clear/end shortcuts and optional timer. Visible local-only capture; no permanent changes to accessibility settings. |
| Disk usage visualizer | File workshop duplicate search; standalone read-only scanner | Bounded cancellable scan of a user-selected directory, size breakdown and drill-down, symlink and mount boundaries, hard-link accounting, partial-result warnings. Show allocated and logical size separately. |
| Cleanup utility | Duplicate detection plus explicit home-folder size/age review and desktop Trash | Preview large, duplicate and stale-file candidates; user selects exact items for recoverable Trash. Revalidate identity, report failures, never auto-delete user files or touch system/package-managed paths. |

## Delivery and verification

1. Extend the existing GTK tool registry; keep one installation, existing CLI
   commands, and the installed companion compatible. Implement Awake and the
   read-only disk scanner independently of compositor privileges.
2. Implement OCR, safer rename transactions, File Locksmith and review-only cleanup.
   Test with synthetic screenshots, temporary files, subprocess fixtures and
   denied-access cases.
3. Expand desktop appearance, shortcut overlay, display control and ZoomIt.
   Validate against isolated GNOME sessions with capability and lifecycle tests.
4. Implement paired cross-computer input last, with a documented threat model,
   explicit per-peer authorization, revocation, disconnect on failure, and
   regression tests for consent and the keyboard escape path. Do not enable it
   automatically or inject input into a locked session.

The GNOME 51 [DisplayConfig interface](https://github.com/GNOME/mutter/blob/51.0/data/dbus-interfaces/org.gnome.Mutter.DisplayConfig.xml) exposes backlight capability separately from logical monitor topology. An unavailable backlight does not establish external DDC/CI support; no hardware control is inferred from connector identity.

A tool is complete only when functionality, regression tests, platform
limitations, and user-facing documentation agree. A planned or unavailable
feature is not advertised as shipped. Keep the existing desktop test suite
and dependency/security gates passing; validate real compositor behavior before
claiming full parity.

Interactive capture uses the [XDG Screenshot portal](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.Screenshot.html) with an explicit user click and local-file response only. The desktop owns target selection and consent; region capture is not advertised where unavailable. ZoomIt is a static presentation canvas, not a live zoom or global input hook.
