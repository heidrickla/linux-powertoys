import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import St from 'gi://St';
import * as Main from 'resource:///org/gnome/shell/ui/main.js';

// Only called by the private two-display driver. Run the same binary the installer placed in HOME.
export async function testLogin({check, processes, chord, focus, launch, capture, clickAt, read, paste, pause, until}) {
    const media = Gio.Subprocess.new(['/usr/libexec/gsd-media-keys'], Gio.SubprocessFlags.NONE);
    processes.push(media);
    await pause(1500);
    await chord(125, 56, 57); // Super Alt Space, since another app reserved Ctrl Alt Space
    await focus('PowerToys Run');
    check('cold start via GNOME global shortcut', true);
    await paste('2.5 Gbps to MB/s');
    await chord(28);
    check('standalone Run copies conversion', await read() === '312.5 MB/s');
    await chord(1);
    await until(() => !global.get_window_actors().some(a =>
        a.meta_window.get_title() === 'PowerToys Run'), 'Run closes');
    const app = new Gio.DBusProxy({
        g_connection: Gio.DBus.session,
        g_name: 'com.heidrickla.LinuxPowerToys',
        g_object_path: '/com/heidrickla/LinuxPowerToys',
        g_interface_name: 'org.gtk.Actions',
        g_flags: Gio.DBusProxyFlags.DO_NOT_AUTO_START | Gio.DBusProxyFlags.DO_NOT_LOAD_PROPERTIES,
    });
    app.init(null);
    await until(() => !app.g_name_owner, 'application bus name released');
    check('result survives launcher exit', await read() === '312.5 MB/s');

    await chord(125, 56, 37); // Super Alt K
    await focus('Shortcut Guide');
    check('global Shortcut Guide opens', true);
    await chord(1);
    await until(() => !global.get_window_actors().some(a => a.meta_window.get_title() === 'Shortcut Guide'), 'guide closes');

    launch('keys');
    const main = await focus('Linux PowerToys');
    const hit = (x, y) => clickAt(main, x, y);
    await pause(500);
    await capture(main, 'shortcut-guide');
    launch('focus');
    await pause(500);
    await chord(125, 56, 57);
    await focus('PowerToys Run');
    await chord(1);
    check('warm launch returns to original window', await focus('Linux PowerToys') === main);

    // Start a real minute now. Exercise the other tools while it runs.
    const notices = [];
    const listener = Main.messageTray.connect('source-added', (_tray, source) =>
        source.connect('notification-added', (_src, n) => {
            if (n.title === 'Focus complete')
                notices.push(GLib.get_monotonic_time());
        }));
    // First motion on a new virtual pointer can stop at the stage edge.
    await hit(455, 492);
    await hit(455, 492);
    await hit(779, 492);
    await chord(29, 30);
    await chord(2);
    await chord(15);
    const start = GLib.get_monotonic_time();
    await hit(618, 540);
    await pause(600);
    await hit(618, 540);
    await pause(1200);
    await capture(main, 'focus-paused');
    await hit(618, 540);

    launch('color');
    await pause(550);
    await hit(635, 356);
    check('initial color', await read() === '#76E1D4');
    await hit(599, 195);
    await until(() => Main.modalCount === 1, 'desktop color picker');
    await chord(1);
    await until(() => Main.modalCount === 0, 'picker cancellation');
    await hit(635, 356);
    check('cancel retains foreground', await read() === '#76E1D4');
    await hit(599, 195);
    await until(() => Main.modalCount === 1, 'desktop color picker reopened');
    await hit(905, 266);
    await until(() => Main.modalCount === 0, 'pixel choice');
    await pause(400);
    await hit(635, 356);
    check('portal returns exact background swatch', await read() === '#141D2E');

    launch('qr');
    await pause(550);
    const text = 'file: notes 50% – test only';
    await hit(397, 318);
    await paste(text);
    await hit(817, 573); // Copy QR
    const formats = St.Clipboard.get_default().get_mimetypes(St.ClipboardType.CLIPBOARD);
    // GDK also offers the ICO image alias text/ico, so read back actual text.
    check('QR offers a PNG without plaintext', formats.includes('image/png') && !await read());
    await hit(550, 174); // Clear the input
    await capture(main, 'qr-cleared');
    await hit(397, 318);
    await chord(29, 30);
    await chord(2); // Deliberately replace the input before decoding the image.
    await hit(467, 733); // Paste image
    await pause(450);
    await hit(610, 594); // Copy decoded text
    check('QR survives an image clipboard round trip', await read() === text);
    await capture(main, 'qr-round-trip');

    main.minimize();
    await until(() => notices.length > 0, 'focus notification in GNOME', 1100);
    await pause(1000);
    Main.messageTray.disconnect(listener);
    check('one completion notification after pause and resume',
        notices.length === 1 && notices[0] - start > 61 * 1000000);
    main.activate(global.get_current_time());
    await focus('Linux PowerToys');
    await chord(29, 17);
}
