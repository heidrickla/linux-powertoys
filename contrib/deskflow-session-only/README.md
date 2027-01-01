# Optional session-only Deskflow backend (Wayland)

The normal Deskflow v1.27.0 build requests persistent portal permission and
clipboard access even with network clipboard sharing disabled. This experimental
four-file patch keeps keyboard/pointer access session-only and does not request
clipboard or additional global shortcuts. RemoteDesktop cancellation/closure
quits instead of automatically trying again. EIS disconnect is likewise terminal; the patch avoids resetting the event queue before Quit, which otherwise could discard the termination event following a denied request. InputCapture uses the standard
non-persistent version-one interface; the compositor still owns consent. No
portal is bypassed. The version response gains the distinct marker `PT_SESSION_ONLY=2`.

Source: [Deskflow v1.27.0](https://github.com/deskflow/deskflow/tree/v1.27.0),
commit `081f6478e654a112168879e67a41ce7d7e4ae3af`.
Deskflow's modified source is subject to the upstream licenses, including GPL-2.0
with the OpenSSL exception and MIT for build configuration; see the license files
here and the original source headers. This directory contains only a source
patch and test, not a binary or upstream checkout.

Validation: the modified core compiled from the exact source on Ubuntu with
Qt 6.11.2, libei 1.5.0 and libportal 0.10.0. A mock portal on a private D-Bus
session observed InputCapture CreateSession (keyboard+pointer), RemoteDesktop
CreateSession and SelectDevices (keyboard+pointer, persist_mode=0, no restore
token) and Start. Both permission denials exited in three consecutive isolated fixture runs after the event-queue termination correction. No clipboard request was
observed; linked dynamic symbols did not include clipboard, restore-token or
global-shortcut calls. This validates the requested permission scope. Actual Wayland input sharing
was separately verified using two disposable Ubuntu 26.10 GNOME 51 Wayland
guests: edge activation, remote F8 and Shift press/release, a remote mouse-button click, local return shortcut
and lock/Stop cleanup. A virtual relative USB mouse was needed to trigger the
barrier; physical devices and other compositors remain unverified. No production
system or desktop was touched.

The optional backend is deliberately separate from the distribution X11 core.
Do not install or enable it automatically. Keep the experimental designation until broader compositor and hardware
coverage is available. Run the supplied
mock portal under a private bus; it returns denial rather than granting
actual input access.

## Build and verify locally

Install the normal development dependencies for Deskflow from your distribution
as appropriate: CMake, Ninja, C++20 compiler, Qt 6 base and Linguist development
tools, libei, libportal, xkbcommon, xkbregistry and OpenSSL development packages.
The Wayland Qt platform plugin is needed when running on a real compositor.
Use a trusted **local checkout** of the exact upstream source commit. From Linux
PowerToys, choose an existing empty output directory and run:

```sh
tools/build-session-only-deskflow.sh /path/to/deskflow-source /path/to/output
tools/verify-wayland-backend.sh /path/to/output/deskflow-core-session-only
```

The build script reads only the exact committed source (not local modifications),
applies the source patch in a temporary worktree, and produces a non-installed
binary. The verification script checks the exact version marker, dynamic
symbols and actual session-only permission requests/denial on a private D-Bus
and private network namespace. It requires Python 3 GI, iproute2, rustc, OpenSSL,
D-Bus, binutils and the ability to create an unprivileged user/network namespace.
A build or test failure does not enable anything.

After independently reviewing and choosing to test it on your desktop, an
administrator can install the verified binary at the fixed path
`/usr/local/bin/deskflow-core-session-only`, owned by root and not group/world
writable. No automatic installation is performed by the suite. The app
requires the exact patched marker, explicit experimental opt-in, a verified
active unlocked local Wayland login and socket, and an available portal with
keyboard and pointer capabilities. Both computers must prepare their own
temporary identities and accept their own desktop consent prompt.

The stock X11 route remains separate. Neither backend is installed, launched or
granted desktop permission simply by building Linux PowerToys.
