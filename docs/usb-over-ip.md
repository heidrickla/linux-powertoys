# USB over IP

Use Linux's native USB/IP host and virtual receiver drivers to share a selected
USB peripheral between two Linux computers. The receiver sees the device as a
local USB device; the sender gives up local control while it is exported.

**USB/IP itself provides no authentication or encryption.** Use only a trusted,
restricted private network, an authenticated encrypted VPN or a separately
managed SSH tunnel. A private address alone does not establish trust. Do not
expose TCP 3240 to the internet or to untrusted LAN clients.

![Sharing a virtual USB serial device in the lab](screenshots/usb-over-ip.png)

## Setup

Install your distribution's USB/IP userspace tools and the modules matching the
running kernel. On Ubuntu, the tools are provided by the matching
`linux-tools-$(uname -r)` package and its common tools; the appropriate modules
package (sometimes `linux-modules-extra-$(uname -r)`) must also be installed.
Use your normal package manager. A graphical PolicyKit authentication agent is
needed for administrator operations from the UI. No package, policy, firewall,
persistent service or module is installed automatically.

- On the sender, use **Load host driver** to request `usbip_host`.
- On the receiver, use **Load receiver driver** to request `vhci_hcd`.
- The sender's administrator must configure and restrict the USB/IP listener.
  The normal Linux `usbipd` daemon listens on TCP 3240 and can listen on all
  interfaces; restrict it to the intended peer(s) using the host firewall or
  isolated network **before** starting it. For a foreground IPv4 test on a
  restricted host, an administrator can run `sudo usbipd -4`. Stop it when
  finished. PowerToys does not start or configure this listener.
- Alternatively, if the sender restricts USB/IP to loopback and provides
  authenticated SSH access, an administrator/user can maintain a local tunnel
  such as `ssh -NT -o ExitOnForwardFailure=yes -L 127.0.0.1:13240:127.0.0.1:3240 user@sender`.
  Verify the SSH host identity using the normal SSH workflow. Enter
  `127.0.0.1` and port `13240` in PowerToys. Keep the tunnel open throughout
  the session and detach before stopping it. The app does not manage SSH
  credentials or tunnels.

Use the native client only with devices and computers you own or are authorized
to operate. Explicit IPv4 private addresses, the 100.64.0.0/10 shared address
range commonly used by private overlays, and 127.0.0.1 are accepted; DNS names,
public addresses and IPv6 are not supported by this version.

## Share, connect, release

1. Open **USB over IP** on the sender. Confirm that its administrator restricted
   the listener; choose a physical peripheral and select **Share device**.
   Review the specific bus ID and vendor/product identity, then authenticate
   through the normal administrator prompt. The app rechecks the device before
   requesting the native bind and verifies its driver afterward.
2. On the receiver, choose **Connect to server**, enter the private address and
   TCP port, confirm trust, and select **List exported devices**. Only that
   endpoint is queried, and a bounded native protocol catalog is parsed.
3. Choose the device and **Attach**. Linux may unconfigure a device after export,
   so the native catalog can omit its interface descriptors. In this case,
   independently verify the noncritical physical device at the sender; the
   separate **Verified at sender, attach** confirmation is required. A device
   already reporting protected classes is not attachable here. An unreported
   interface is not proof of safety. Verify trust before importing any USB
   device because its descriptors and behavior cannot be authenticated by USB/IP.
4. The receiver displays the newly enumerated port only after checking the
   remote kernel device identity and its enumerated vendor/product. Open
   **Attached ports** to view current state and detach, then **Refresh local
   state** on the sender and **Stop sharing**. Close applications using a device
   before disconnecting it.

![Remote catalog for the actual test device](screenshots/usb-ip-catalog.png)
![The receiver's imported virtual port](screenshots/usb-ip-attached.png)

Loading a module is separate from sharing. Device and port changes require a
specific confirmation and normal system administrator authorization. The app
uses only fixed, root-owned native tools and bounded one-shot commands; it
does not install administrator permissions. Keep the physical device and peer
unchanged while an authorization prompt is open: native USB/IP identifies
devices by bus ID, so physical replacement or concurrent operations can race
the check. Refresh if anything changed; a failed or timed-out command may have
partially changed state. Do not retry blindly.

The initial local share guard excludes hubs, detected HID, mass-storage,
smart-card and network interfaces, imported devices, and incomplete local
interface data. This is a conservative usability guard, not a security boundary
or proof of a device's actual behavior. Storage imported by other tools must be
safely released using those tools. Do not attach or export keyboards, disks,
credentials or critical hardware. Displayed vendor/product IDs are not
authenticated identities.

**Connections and exports are kernel state.** They can survive closing the
app, and are never automatically started or torn down merely by opening or
closing a window. Explicitly detach, stop sharing, and have the administrator
stop the listener when finished. If an administrator changes state outside
PowerToys, use **Refresh local state**.

## Verification

On January 1, 2027, two disposable Ubuntu 26.10 GNOME Wayland guests running
Linux 7.3.0-11 tested a QEMU FT232 USB serial peripheral on a private point-to-point
network. The sender's guest firewall allowed TCP 3240 only from the receiver.
The actual GTK app loaded both kernel drivers via PolicyKit, bound the physical
virtual device, listed the native server catalog (which omitted interfaces),
and imported the device as `/dev/ttyUSB0`. A second test with a private virtual
serial socket exchanged exact synthetic byte sequences in both directions.
The first test verified explicit detach, empty virtual port, removal of the
receiver device, and restoration of the sender's FTDI driver. The second
verified physical removal cleared the receiver's virtual port. An unchecked
share and cancelled administrator authorization left the device unbound.
Both guests were shut down; no live host USB device or listener was changed.

Unit tests cover input validation, bounded binary catalog parsing including
unconfigured exports, malformed/truncated replies, fragmented loopback
catalog communication, and virtual port state. The isolated GTK verification
suite opens the actual tool page. These tests are not a claim of physical USB
device compatibility, Windows interoperability, storage safety or universal
latency/isochronous performance.

Protocol reference: [Linux kernel USB/IP protocol](https://docs.kernel.org/usb/usbip_protocol.html).
