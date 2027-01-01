import Clutter from 'gi://Clutter';
import GLib from 'gi://GLib';
import St from 'gi://St';
import * as Main from 'resource:///org/gnome/shell/ui/main.js';

export function rectangle(a, b) {
    const left = Math.min(a.x, b.x);
    const top = Math.min(a.y, b.y);
    return {left, top, width: Math.abs(a.x - b.x) + 1, height: Math.abs(a.y - b.y) + 1};
}

function labelOnScreen(label, x, y) {
    const monitor = Main.layoutManager.monitors.find(m =>
        x >= m.x && y >= m.y && x < m.x + m.width && y < m.y + m.height)
        ?? Main.layoutManager.primaryMonitor;
    const w = label.get_preferred_width(-1)[1];
    const h = label.get_preferred_height(w)[1];
    label.set_position(Math.max(monitor.x + 8, Math.min(monitor.x + monitor.width - w - 8, x + 20)),
        Math.max(monitor.y + 8, Math.min(monitor.y + monitor.height - h - 8, y + 24)));
}

// The ruler measures logical desktop coordinates. It never requests a screen capture.
export function ruler(stage, close) {
    const box = new St.Widget({style_class: 'pt-ruler-box', visible: false});
    const caption = new St.Label({style_class: 'pt-guide',
        text: 'Drag to measure     /     Enter copies the size     /     Esc closes'});
    stage.add_child(box);
    stage.add_child(caption);
    stage.set_cursor_type(Clutter.CursorType.CROSSHAIR);
    labelOnScreen(caption, ...global.get_pointer());
    let start;
    let size = '';
    const pan = new Clutter.PanGesture();
    pan.set_begin_threshold(0);
    const coords = () => {
        const {x, y} = pan.get_centroid_abs();
        return {x: Math.floor(x), y: Math.floor(y)};
    };
    const update = () => {
        if (!start)
            return;
        const end = coords();
        const rect = rectangle(start, end);
        box.set_position(rect.left, rect.top);
        box.set_size(rect.width, rect.height);
        box.show();
        size = rect.width + ' × ' + rect.height;
        caption.text = size + ' px     /     x ' + rect.left + '   y ' + rect.top + '     /     Enter to copy';
        labelOnScreen(caption, end.x, end.y);
    };
    pan.connect('recognize', () => {
        start = coords();
        update();
    });
    pan.connect('pan-update', update);
    pan.connect('end', () => { update(); start = null; });
    pan.connect('cancel', () => { start = null; });
    stage.add_action(pan);
    stage.connect('button-press-event', (_actor, event) => {
        if (event.get_button() === Clutter.BUTTON_SECONDARY) {
            close();
            return Clutter.EVENT_STOP;
        }
        return Clutter.EVENT_PROPAGATE;
    });
    stage.connect('key-press-event', (_actor, event) => {
        const key = event.get_key_symbol();
        if (key === Clutter.KEY_Escape)
            close();
        if (size && (key === Clutter.KEY_Return || key === Clutter.KEY_KP_Enter)) {
            St.Clipboard.get_default().set_text(St.ClipboardType.CLIPBOARD, size);
            close();
        }
        return Clutter.EVENT_STOP;
    });
}

// A static, click-through marker helps with two wide displays and reduced motion.
export class Beacon {
    show() {
        this.hide();
        const [x, y] = global.get_pointer();
        const monitors = Main.layoutManager.monitors;
        const monitor = monitors.find(m =>
            x >= m.x && y >= m.y && x < m.x + m.width && y < m.y + m.height);
        if (!monitor)
            return;
        const marker = new St.Widget({reactive: false, width: global.stage.width,
            height: global.stage.height});
        this._marker = marker;
        Main.uiGroup.add_child(marker);
        const ring = new St.Widget({style_class: 'pt-beacon',
            x: x - 48, y: y - 48, width: 96, height: 96});
        marker.add_child(ring);
        const screen = [...monitors].sort((a, b) => a.x - b.x || a.y - b.y).indexOf(monitor) + 1;
        const tag = new St.Label({style_class: 'pt-guide', text:
            'Display ' + screen + '     /     x ' + (x - monitor.x) + '   y ' + (y - monitor.y)});
        marker.add_child(tag);
        labelOnScreen(tag, x, y + 36);
        this._timer = GLib.timeout_add(GLib.PRIORITY_DEFAULT, 1450, () => {
            this._timer = 0;
            this.hide();
            return GLib.SOURCE_REMOVE;
        });
    }
    hide() {
        if (this._timer)
            GLib.Source.remove(this._timer);
        this._timer = 0;
        this._marker?.destroy();
        this._marker = null;
    }
}
