import Gtk from 'gi://Gtk?version=4.0';
import GLib from 'gi://GLib';
import Gio from 'gi://Gio';

const app = new Gtk.Application({application_id: 'org.example.' + ARGV[0],
    flags: Gio.ApplicationFlags.NON_UNIQUE});
app.connect('activate', () => {
    const w = new Gtk.ApplicationWindow({application: app, title: ARGV[1],
        default_width: 440, default_height: 330});
    w.set_child(new Gtk.Label({label: ARGV[1]}));
    w.present();
    GLib.timeout_add_seconds(GLib.PRIORITY_DEFAULT, 45, () => {
        app.quit();
        return GLib.SOURCE_REMOVE;
    });
});
app.run([]);
