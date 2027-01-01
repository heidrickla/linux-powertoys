# Mouse without Borders

Use a distribution-installed Deskflow core as an optional, independently maintained
back end. Linux PowerToys owns the explicit session controls and the pairing UI;
do not copy Deskflow source, bundle its executable, or start its daemon. The
backend is GPL-2.0 with an OpenSSL exception. Lan Mouse is another Rust
implementation with certificate authentication, but was not present in the
current distribution package index; do not silently download an executable.

## Confirmed contract

- [Deskflow v1.27.0](https://github.com/deskflow/deskflow/tree/v1.27.0), inspected
  at commit 081f6478e654a112168879e67a41ce7d7e4ae3af. Ubuntu package version
  1.27.0+dfsg-1, exact archive SHA512 verified from signed package metadata.
- The core accepts server/client modes and an explicit settings file. Version
  1.27 moved computer names to the INI computer sections; external layout holds
  link and shortcut definitions. Enable TLS and peer fingerprint checks explicitly
  and disable clipboard transfer. Both sides must independently verify the
  opposite certificate fingerprint; no trust-on-first-use or auto-authorization.
- In a network namespace with private loopback only and two independently
  created Xvfb displays, a fresh pair of synthetic TLS certificates was rejected
  when the client fingerprint was absent, then authenticated with both exact
  SHA-256 fingerprints. Logs showed TLS 1.3 AES-256-GCM and peer confirmation
  on both sides. Synthetic F8 input arrived on the receiving fixture after a
  right-edge crossing; Ctrl+Alt+Escape returned to the primary fixture.
  This is not evidence of live GNOME/Wayland operation, locked-session behavior,
  or reliable held-key cleanup on every compositor. Separate graceful SIGTERM and abrupt termination fixtures released a held Shift key on the receiver. Clipboard contents were not transferred, but the receiver’s synthetic clipboard became empty at connect (the controller’s clipboard was unchanged). The product must prominently warn about this before enabling the receiver; do not silently read or restore sensitive clipboard data.

## Native session requirements

1. Explicit Prepare Pairing generates only a temporary, private identity on
   the current machine; display its public SHA-256 certificate fingerprint,
   never the private key. Require a distinct peer name, verified fingerprint,
   explicit network address and chosen edge. No machine discovery or network
   actions on app startup.
2. Allow only the installed, reviewed backend version and numeric private LAN
   addresses. Bind the server to the selected local interface, not all interfaces.
   Generate bounded configuration from validated fields; avoid shell expansion
   and user-provided config files. Use an isolated runtime/config/state directory,
   fresh certificate validity, and no persisted authorizations.
3. Start only after affirmative user action on both endpoints and preflight an
   active, local, unlocked X11 desktop, verified against logind. Wayland is available only as explicit experimental opt-in with a separately installed session-only backend and normal compositor consent. The local runtime directory and display socket, portal capabilities, logind session and lock state must validate. Never open a device directly, request
   elevated permissions, bypass a portal, restore remote desktop tokens from a
   prior session, or auto-start a service.
4. Keep a visible active-state and stop button, local return shortcut, bounded
   duration, and graceful stop on close, session lock/inactive state or backend
   failure. Do not claim connected until confirmed by the backend. Treat missing
   or inconsistent login state as unavailable. Logind properties and signals:
   [org.freedesktop.login1](https://www.freedesktop.org/software/systemd/man/latest/org.freedesktop.login1.html).
5. Test rejected/accepted peers, edge switching, input and release on disconnect,
   no clipboard transfer or unintended clipboard changes, process/identity
   lifecycle, and unsupported compositor paths. No tests on a real user's
   desktop or unrelated network systems.

## Scope and remaining validation

Clipboard sharing disabled is confirmed by actual isolated test; the receiver may lose its current clipboard. Both graceful and abrupt disconnect released a held modifier in Xvfb. The native GTK controller validates the display and logind session, creates a temporary identity only after Prepare, supervises one backend process with a parent-pipe lifetime and a 30-minute deadline, and stops on lock, sleep, inactive/unavailable session, hidden page or close. It reports a running supervisor, not a confirmed peer connection. The X11 backend itself was tested end-to-end in isolated Xvfb; the complete native Wayland session was subsequently exercised in isolated GNOME guests.

The Wayland source at the tested upstream revision requests persistent portal grants and clipboard access independently of the configured network clipboard flag. A fresh config prevents restore-token reuse by this app but does not change backend requests; those permissions are broader than the session-only contract. The experimental Wayland route uses a separately compiled, reviewed session-only variant, never the stock persistent backend. See [source patch and build instructions](../contrib/deskflow-session-only/README.md). The patched version was compiled and exercised with a private mock portal; actual input transfer was subsequently verified in two disposable Ubuntu 26.10 virtual machines running GNOME 51, both active, unlocked Wayland seats. Each native GTK app prepared fresh identities and verified the peer fingerprint. Both real compositor dialogs were explicitly accepted. The controller used a virtual relative USB mouse (the virtual absolute tablet did not activate the pointer barrier). The following results were observed on 2027-01-01:

- The peer connection used the selected private interfaces; the diagnostic run verified mutual fingerprints and TLS 1.3.
- A synthetic local F8 press/release stayed on the controller. Crossing its right edge sent the next F8 and Shift press/release only to the receiver.
- A separate repeat session delivered a controller-generated left-button click to the receiver's maximized fixture button following relative pointer movement. No receiver-side click was sent during this step.
- Ctrl+Alt+Escape returned control; the next F8 stayed on the controller.
- Locking the receiver ended its backend and disconnected the peer; pressing Stop on the controller closed the listener. Current pairing directories were removed on those normal stop paths.
- This is real GNOME compositor and application evidence, not a physical-hardware, KDE/wlroots, cross-platform, or general compatibility claim. Absolute pointing devices, held-key release on Wayland, and live portal denial require additional coverage. The mocked denial and X11 held-key checks remain separate evidence.

The reproducible optional backend fixture is `tools/verify-mouse-backend.sh`
(pass the path of a trusted Deskflow 1.27.0 binary and TERM or KILL). It creates
a separate user/network namespace and two Xvfb displays, then uses the actual
PowerToys configuration generator. It ran successfully with both TERM and KILL.
It deliberately uses synthetic inputs only. The normal unit suite additionally
tests private identity creation and fingerprint, deletion, fail-closed desktop
state and child reaping on stop, lock and deadline.
