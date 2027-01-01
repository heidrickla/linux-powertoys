import Clutter from 'gi://Clutter';
import GLib from 'gi://GLib';
import Gio from 'gi://Gio';
import Meta from 'gi://Meta';
import Shell from 'gi://Shell';
import St from 'gi://St';

import * as Main from 'resource:///org/gnome/shell/ui/main.js';
import {Extension} from 'resource:///org/gnome/shell/extensions/extension.js';
import {frame, surfaces, workArea} from './geometry.js';
import {Beacon, ruler} from './instruments.js';

const APP = 'com.heidrickla.LinuxPowerToys';
const PATH = '/com/heidrickla/LinuxPowerToys/Desk';
const API = '<node><interface name="' + APP + '.Desk">' +
    '<method name="Command"><arg type="s" direction="in"/>' +
    '<arg type="s" direction="out"/></method></interface></node>';

function monitors() {
    const ws = global.workspace_manager.get_active_workspace();
    const logical = global.backend.get_monitor_manager().get_logical_monitors();
    return Main.layoutManager.monitors.map(m => {
        // Pick a stable identity even when a mirror reconnects in a different order.
        const group = logical.find(l => l.get_number() === m.index);
        const connector = group?.get_monitors().map(d => d.get_connector()).sort()[0];
        const {x, y, width, height} = ws.get_work_area_for_monitor(m.index);
        return {index: m.index, connector: connector ?? 'Display-' + m.index,
            x, y, width, height, primary: m.index === global.display.get_primary_monitor()};
    }).sort((a, b) => a.x - b.x || a.y - b.y);
}

function appId(w) {
    return w.get_gtk_application_id() || w.get_wm_class() ||
        Shell.WindowTracker.get_default().get_window_app(w)?.get_id() || '';
}

function eligible(w) {
    return w && w.get_window_type() === Meta.WindowType.NORMAL && !w.is_skip_taskbar() &&
        !w.is_fullscreen() && w.get_monitor() >= 0 && appId(w) !== APP &&
        w.located_on_workspace(global.workspace_manager.get_active_workspace());
}

function windows() {
    return global.display.get_tab_list(Meta.TabList.NORMAL,
        global.workspace_manager.get_active_workspace()).filter(eligible);
}

function describe(w) {
    const {x, y, width, height} = w.get_frame_rect();
    return {id: w.get_stable_sequence(), app: appId(w),
        title: (w.get_title() ?? '').slice(0, 180), above: w.is_above(),
        monitor: w.get_monitor(), x, y, width, height, maximized: w.is_maximized(), flags: w.get_maximize_flags(),
        minimized: w.minimized};
}

function move(w, monitor, rect) {
    if (w.minimized)
        w.unminimize();
    if (w.get_maximize_flags())
        w.unmaximize();
    if (monitor !== undefined && w.get_monitor() !== monitor)
        w.move_to_monitor(monitor);
    w.move_resize_frame(true, rect.x, rect.y, rect.width, rect.height);
}

function readPlan() {
    const path = GLib.build_filenamev([GLib.get_user_config_dir(), 'linux-powertoys', 'desk.json']);
    try {
        const file = Gio.File.new_for_path(path);
        const info = file.query_info('standard::size,standard::type',
            Gio.FileQueryInfoFlags.NOFOLLOW_SYMLINKS, null);
        if (info.get_file_type() !== Gio.FileType.REGULAR || info.get_size() > 1048576)
            return null;
        const [, data] = GLib.file_get_contents(path);
        return JSON.parse(new TextDecoder().decode(data));
    } catch {
        return null;
    }
}

export default class PowerToys extends Extension {
    enable() {
        this._keys = new Map();
        this._history = [];
        this._beacon = new Beacon();
        this._bind('<Super><Alt>z', () => this._select());
        this._bind('<Super><Alt>r', () => this._measure());
        this._bind('<Super><Alt>p', () => this._beacon.show());
        this._bind('<Super><Alt>t', () => this._pin(global.display.focus_window));
        this._bind('<Super><Alt>u', () => this._undo());
        this._bind('<Super><Alt>k', () => {
            const app = GLib.build_filenamev([GLib.get_home_dir(), '.local', 'bin', 'linux-powertoys']);
            Gio.Subprocess.new([app, 'guide'], Gio.SubprocessFlags.NONE);
        });
        this._pressed = global.display.connect('accelerator-activated', (_d, n) => {
            try {
                this._keys.get(n)?.run();
            } catch (e) {
                Main.notify('Linux PowerToys', e.message);
            }
        });
        this._monitorsChanged = Main.layoutManager.connect('monitors-changed', () => {
            this._close();
            this._beacon.hide();
            this._history = [];
        });
        this._api = Gio.DBusExportedObject.wrapJSObject(API, this);
        this._api.export(Gio.DBus.session, PATH);
    }

    disable() {
        this._close();
        this._beacon.hide();
        this._api?.unexport();
        this._api = null;
        Main.layoutManager.disconnect(this._monitorsChanged);
        global.display.disconnect(this._pressed);
        for (const id of this._keys.keys()) {
            Main.wm.allowKeybinding(Meta.external_binding_name_for_action(id), Shell.ActionMode.NONE);
            global.display.ungrab_accelerator(id);
        }
        this._history = [];
        this._keys.clear();
    }

    _bind(shortcut, run) {
        const id = global.display.grab_accelerator(shortcut, Meta.KeyBindingFlags.IGNORE_AUTOREPEAT);
        if (id !== Meta.KeyBindingAction.NONE) {
            Main.wm.allowKeybinding(Meta.external_binding_name_for_action(id), Shell.ActionMode.NORMAL);
            this._keys.set(id, {shortcut, run});
        }
    }

    // Accept only the current application owner. Never expose window titles on a public property.
    CommandAsync([payload], invocation) {
        const api = this._api;
        const bus = invocation.get_connection();
        bus.call('org.freedesktop.DBus', '/org/freedesktop/DBus', 'org.freedesktop.DBus',
            'GetNameOwner', new GLib.Variant('(s)', [APP]), new GLib.VariantType('(s)'),
            Gio.DBusCallFlags.NONE, 1200, null, (conn, res) => {
                try {
                    const [owner] = conn.call_finish(res).deepUnpack();
                    if (this._api !== api || owner !== invocation.get_sender() || payload.length > 65536 ||
                        Main.sessionMode.isLocked || Main.sessionMode.isGreeter)
                        throw new Error('Open Linux PowerToys in your unlocked desktop.');
                    const response = this._command(JSON.parse(payload));
                    invocation.return_value(new GLib.Variant('(s)', [JSON.stringify(response)]));
                } catch (e) {
                    invocation.return_dbus_error(APP + '.RequestError', e.message);
                }
            });
    }

    _command(request) {
        switch (request.op) {
        case 'status':
            return {monitors: monitors(), windows: windows().map(describe), supports_span: true,
                shortcuts: [...this._keys.values()].map(k => k.shortcut),
                undo: this._history.some(item => item.workspace === global.workspace_manager.get_active_workspace())};
        case 'shelf': {
            const shelf = global.display.focus_window;
            if (!shelf || appId(shelf) !== APP || shelf.get_title() !== 'File shelf')
                throw new Error('Focus the file shelf to pin it.');
            shelf.is_above() ? shelf.unmake_above() : shelf.make_above();
            return shelf.is_above();
        }
        case 'ruler':
            this._measure();
            return {message: 'Drag to measure. Enter copies the size.'};
        case 'pointer':
            this._beacon.show();
            return {message: 'Pointer marked'};
        case 'pin':
            return this._pin(windows().find(w => w.get_stable_sequence() === request.id));
        case 'place':
            return this._place(request.moves);
        case 'undo':
            return this._undo();
        default:
            throw new Error('Unknown desktop control');
        }
    }

    _remember(changes) {
        this._history.push({workspace: global.workspace_manager.get_active_workspace(), changes});
        if (this._history.length > 12)
            this._history.shift();
    }

    _pin(w) {
        if (!eligible(w))
            throw new Error('Choose an app window on this workspace.');
        const above = w.is_above();
        this._remember([{id: w.get_stable_sequence(), above}]);
        above ? w.unmake_above() : w.make_above();
        return {message: above ? 'Window unpinned' : 'Window pinned above others'};
    }

    _place(moves) {
        const displays = monitors();
        const active = windows();
        const used = new Set();
        if (!Array.isArray(moves) || !moves.length || moves.length > 64)
            throw new Error('Assign at least one window.');
        const list = moves.map(m => {
            const screen = workArea(displays, m);
            const w = active.find(win => win.get_stable_sequence() === m.id);
            if (!screen || !w || used.has(m.id))
                throw new Error('The desktop changed. Refresh the window list and try again.');
            used.add(m.id);
            const rect = frame(screen, m.zone, m.gap);
            if (rect.width < 100 || rect.height < 80 || (!w.is_maximized() && !w.allows_resize()))
                throw new Error('This window needs a larger zone or a resizable app.');
            // A straddling window can belong to either display. Do the move
            // in stage coordinates without first jumping to one of them.
            return {w, monitor: screen.right ? undefined : screen.index, rect};
        });
        this._remember(list.map(({w}) => {
            const {id, monitor, x, y, width, height, flags, minimized} = describe(w);
            return {id, monitor, x, y, width, height, flags, minimized};
        }));
        for (const {w, monitor, rect} of list)
            move(w, monitor, rect);
        return {message: 'Layout requested for ' + list.length + (list.length === 1 ? ' window' : ' windows')};
    }

    _undo() {
        const ws = global.workspace_manager.get_active_workspace();
        const index = this._history.findLastIndex(item => item.workspace === ws);
        if (index === -1)
            throw new Error('No changes to undo on this workspace.');
        const changes = this._history.splice(index, 1)[0].changes;
        const active = windows();
        let restored = 0;
        for (const prev of changes) {
            const w = active.find(win => win.get_stable_sequence() === prev.id);
            if (!w)
                continue;
            if (prev.monitor === undefined) {
                prev.above ? w.make_above() : w.unmake_above();
            } else {
                move(w, prev.monitor, prev);
                if (prev.flags)
                    w.set_maximize_flags(prev.flags);
                if (prev.minimized)
                    w.minimize();
            }
            restored++;
        }
        return {message: restored === changes.length ? 'Last change undone' :
            'Restored ' + restored + ' of ' + changes.length + ' windows'};
    }

    _select() {
        const w = global.display.focus_window;
        if (!eligible(w) || this._overlay)
            throw new Error('Focus a resizable app window first.');
        this._modal('pt-fill', parent => this._zones(parent, w));
    }

    _measure() {
        this._modal('pt-measure', parent => ruler(parent, () => this._close()));
    }

    _modal(style, setup) {
        if (this._overlay || Main.modalCount || Main.sessionMode.isLocked || Main.overview.visible)
            throw new Error('Close the current overlay first.');
        this._beacon.hide();
        const parent = new St.Widget({style_class: style, reactive: true, can_focus: true});
        parent.set_size(global.stage.width, global.stage.height);
        this._overlay = parent;
        try {
            Main.uiGroup.add_child(parent);
            this._grab = Main.pushModal(parent, {actionMode: Shell.ActionMode.POPUP});
            setup(parent);
            parent.grab_key_focus();
        } catch (e) {
            this._close();
            throw e;
        }
    }

    _zones(parent, w) {
        const displays = surfaces(readPlan(), monitors());
        let current = Math.max(0, displays.findIndex(s => s.index === w.get_monitor()));
        const targets = [];
        const id = w.get_stable_sequence();
        const pick = target => {
            this._close();
            try {
                this._place([target]);
            } catch (e) {
                Main.notify('Linux PowerToys', e.message);
            }
        };
        displays.forEach((screen, d) => {
            const {zones, gap, connector, right} = screen;
            zones.forEach((zone, z) => {
                const rect = frame(screen, zone, gap);
                const button = new St.Button({label: String(z + 1), style_class: 'pt-zone',
                    x: rect.x, y: rect.y, width: rect.width, height: rect.height});
                const target = {id, connector, right, zone, gap};
                button.connect('clicked', () => pick(target));
                parent.add_child(button);
                targets.push({button, d, z, target});
            });
        });
        const hint = new St.Label({style_class: 'pt-guide',
            text: displays.length > 1
                ? 'Pick a zone by number or click     /     Tab switches display     /     Esc cancels'
                : 'Pick a zone by number or click     /     Esc cancels'});
        parent.add_child(hint);
        const highlight = () => {
            for (const {button, d} of targets) {
                if (current === d)
                    button.add_style_class_name('pt-selected');
                else
                    button.remove_style_class_name('pt-selected');
            }
            const screen = displays[current];
            hint.set_position(screen.x + Math.max(0, (screen.width - hint.get_preferred_width(-1)[1]) / 2),
                screen.y + screen.height - 70);
        };
        highlight();
        parent.connect('key-press-event', (_obj, event) => {
            const key = event.get_key_symbol();
            if (key === Clutter.KEY_Escape)
                this._close();
            else if (key === Clutter.KEY_Tab) {
                current = (current + 1) % displays.length;
                highlight();
            } else {
                const choice = targets.find(t => t.d === current && t.z === key - Clutter.KEY_1);
                if (choice)
                    pick(choice.target);
            }
            return Clutter.EVENT_STOP;
        });
        parent.connect('button-press-event', (_obj, event) => {
            if (event.get_button() === Clutter.BUTTON_SECONDARY)
                this._close();
            return Clutter.EVENT_STOP;
        });
    }

    _close() {
        if (this._grab)
            Main.popModal(this._grab);
        this._grab = null;
        this._overlay?.destroy();
        this._overlay = null;
    }
}
