import Shell from 'gi://Shell';
import {testLogin} from './login.js';
import {testSpan} from './span.js';
import St from 'gi://St';
import Clutter from 'gi://Clutter';
import GLib from 'gi://GLib';
import Gio from 'gi://Gio';
import * as Main from 'resource:///org/gnome/shell/ui/main.js';
import {Extension} from 'resource:///org/gnome/shell/extensions/extension.js';

Gio._promisify(Shell.Screenshot.prototype, 'screenshot_stage_to_content');
Gio._promisify(Shell.Screenshot, 'composite_to_stream');

const pause = ms => new Promise(resolve =>
    GLib.timeout_add(GLib.PRIORITY_DEFAULT, ms, () => {
        resolve();
        return GLib.SOURCE_REMOVE;
    }));

async function until(condition, label, rounds = 60) {
    for (let n = 0; n < rounds; ++n) {
        const value = condition();
        if (value)
            return value;
        await pause(60);
    }
    throw new Error('Timeout waiting for ' + label);
}

export default class DeskTest extends Extension {
    enable() {
        if (!GLib.getenv('PT_LAB') || !GLib.getenv('PT_FIXTURE') ||
            GLib.getenv('GSETTINGS_BACKEND') !== 'keyfile' ||
            GLib.getenv('PT_LAB') !== GLib.get_home_dir() || GLib.getenv('DISPLAY'))
            return;
        GLib.timeout_add(GLib.PRIORITY_DEFAULT, 1600, () => {
            this.run().then(() => this.end({ok: true})).catch(e =>
                this.end({ok: false, error: e.message,
                    focus: global.display.focus_window?.get_title(), overview: Main.overview.visible, modal: Main.modalCount,
                    windows: global.get_window_actors().map(a =>
                        [a.meta_window.get_title(), a.meta_window.get_gtk_application_id()]),
                    stack: e.stack}));
            return GLib.SOURCE_REMOVE;
        });
    }
    disable() {}

    end(result) {
        GLib.file_set_contents(GLib.getenv('PT_LAB') + '/result.json',
            JSON.stringify({...result, checks: this.checks}));
        for (const p of this.processes ?? []) {
            try { p.force_exit(); } catch {}
        }
        global.context.terminate();
    }

    async run() {
        this.processes = [];
        this.checks = [];
        const check = (label, value) => {
            if (!value)
                throw new Error('Failed ' + label);
            this.checks.push(label);
        };
        const desk = Main.extensionManager.lookup('linux-powertoys@heidrickla')?.stateObj;
        check('companion enabled', !!desk);
        await until(() => Main.actionMode !== Shell.ActionMode.NONE, 'Shell startup', 200);
        Main.overview.hide();
        await until(() => Main.actionMode === Shell.ActionMode.NORMAL, 'desktop shortcuts');
        const status = () => desk._command({op: 'status'});
        const mirror = GLib.getenv('PT_MIRROR') === '1';
        const setMirror = async enabled => {
            const command = Gio.Subprocess.new([
                'gdctl', 'set', '-L', ...(enabled ? ['-M', 'Meta-1'] : []),
                '-M', 'Meta-0', '--x', '0', '--y', '0',
                '-L', '-M', 'Meta-2', '--primary', '--x', '2560', '--y', '0',
                ...(enabled ? [] : ['-L', '-M', 'Meta-1', '--x', '5120', '--y', '0']),
            ], Gio.SubprocessFlags.NONE);
            await command.wait_check_async(null);
        };
        if (mirror) {
            // Reconfiguring during Shell startup can leave shortcuts inactive.
            check('only virtual outputs', status().monitors.map(m => m.connector).sort().join() ===
                'Meta-0,Meta-1,Meta-2');
            await setMirror(true);
            await until(() => status().monitors.length === 2 && status().monitors[1].primary,
                'mirrored pair plus primary');
        }
        const [left, right] = status().monitors;
        check('two work areas', status().monitors.length === 2 && left.connector !== right.connector);
        if (mirror) {
            const groups = global.backend.get_monitor_manager().get_logical_monitors();
            check('three cables, two targets and a stable left connector',
                groups.some(g => g.get_monitors().length === 2) && left.connector === 'Meta-0' &&
                right.connector === 'Meta-2' && right.primary);
        }
        check('six accelerator grabs including Shortcut Guide', status().shortcuts.length === 6 && status().shortcuts.includes('<Super><Alt>k'));
        const fixture = (name, title) => {
            const p = Gio.Subprocess.new(['gjs', '-m', GLib.getenv('PT_FIXTURE'), name, title],
                Gio.SubprocessFlags.NONE);
            this.processes.push(p);
        };
        fixture('Editor', 'Project notes');
        fixture('Terminal', 'Build output');
        await until(() => status().windows.length === 2, 'two GTK windows');
        await pause(450);
        const original = status().windows;
        const [a,b] = original;
        const rect = w => [w.x,w.y,w.width,w.height].join();
        const one = id => status().windows.find(w => w.id === id);
        const full = {x: 0, y: 0, width: 10000, height: 10000};
        const first = {id: a.id, connector: left.connector, zone: full, gap: 12};
        const second = {id: b.id, connector: right.connector,
            zone: {...full, x: 5000, width: 5000}, gap: 12};
        let refused = false;
        try {
            desk._command({op: 'place', moves: [first, {...second, id: -1}]});
        } catch { refused = true; }
        await pause(180);
        check('stale selection changes nothing', refused && rect(one(a.id)) === rect(a) && !status().undo);
        desk._command({op: 'place', moves: [first, second]});
        await until(() => one(a.id).width === left.width - 24 && one(b.id).monitor === right.index &&
            one(b.id).width === Math.floor((right.width - 12) / 2) - 12, 'tiling both monitors');
        check('two real windows moved', one(a.id).x === left.x + 12 &&
            one(b.id).x === right.x + 12 + Math.round((right.width - 12) / 2));
        desk._command({op:'pin', id:a.id});
        check('pin', one(a.id).above);
        desk._command({op:'undo'});
        check('undo pin', !one(a.id).above);
        desk._command({op:'undo'});
        await until(() => original.every(w => rect(one(w.id)) === rect(w)), 'restore original frames');
        check('one undo restores both windows', !status().undo);

        const seat = global.stage.get_context().get_backend().get_default_seat();
        const keyboard = seat.create_virtual_device(Clutter.InputDeviceType.KEYBOARD_DEVICE);
        const press = (keys, state) => {
            for (const key of keys)
                keyboard.notify_key(GLib.get_monotonic_time(), key, state);
        };
        const chord = async (...keys) => {
            press(keys, Clutter.KeyState.PRESSED);
            await pause(65);
            press(keys.reverse(), Clutter.KeyState.RELEASED);
            await pause(120);
        };
        const focused = global.display.focus_window;
        const id = focused.get_stable_sequence();
        await chord(125,56,44);
        check('Super Alt Z opens overlay', desk._overlay?.visible);
        await chord(1);
        check('Escape releases modal', !desk._overlay && Main.modalCount === 0);
        await chord(125,56,44);
        await chord(15);
        await chord(3);
        const other = original.find(w => w.id === id).monitor === left.index ? right : left;
        await until(() => one(id).monitor === other.index, 'Tab to other monitor and zone 2');
        check('keyboard cross-display snap', !desk._overlay && Main.modalCount === 0);
        await chord(125,56,22);
        await until(() => original.every(w => rect(one(w.id)) === rect(w)), 'undo shortcut');
        check('Super Alt U restores geometry', !status().undo);
        await chord(125,56,20);
        check('Super Alt T pins', one(id).above);
        await chord(125,56,20);
        check('Super Alt T unpins', !one(id).above);
        await chord(125,56,22);
        check('undo unpin restores pin', one(id).above && status().undo);
        await chord(125,56,22);
        check('undo pin restores original history', !one(id).above && !status().undo);
        let rolledBack = false;
        try { desk._modal('pt-fill', () => { throw new Error('synthetic failure'); }); }
        catch (err) { rolledBack = err.message === 'synthetic failure'; }
        check('overlay failure releases grab', rolledBack && !desk._overlay && !Main.modalCount);
        await chord(125,56,25);
        check('pointer beacon takes no grab', !!desk._beacon._marker && !Main.modalCount);
        await chord(125,56,19);
        check('ruler acquires grab', !!desk._overlay && Main.modalCount === 1);
        const pointer = seat.create_virtual_device(Clutter.InputDeviceType.POINTER_DEVICE);
        const motion = (x,y) => pointer.notify_absolute_motion(GLib.get_monotonic_time(), x, y);
        const click = state => pointer.notify_button(GLib.get_monotonic_time(), Clutter.BUTTON_PRIMARY, state);
        // The new virtual pointer first enters the stage at its top edge.
        motion(100,100);
        await pause(60);
        motion(250,300);
        await pause(60);
        const initialPointer = global.get_pointer().slice(0,2);
        check('pointer reaches measurement origin', initialPointer[0] === 250 && initialPointer[1] === 300);
        click(Clutter.ButtonState.PRESSED);
        await pause(90);
        motion(320,330);
        await pause(100);
        motion(449,399);
        await pause(80);
        click(Clutter.ButtonState.RELEASED);
        await pause(160);
        const caption = desk._overlay.get_children()[1].text;
        check('pointer reaches measurement end', global.get_pointer().slice(0,2).join() === '449,399');
        check('logical-pixel ruler ' + caption, caption.startsWith('200 × 100 px'));
        await chord(28);
        check('ruler exits on Enter', !desk._overlay && !Main.modalCount);
        await chord(125,56,19);
        await chord(1);
        check('ruler cancels cleanly', !desk._overlay && !Main.modalCount);
        const clipboard = St.Clipboard.get_default();
        const read = () => new Promise(resolve =>
            clipboard.get_text(St.ClipboardType.CLIPBOARD, (_c, s) => resolve(s)));
        check('ruler copies size', await read() === '200 × 100');
        await until(() => !desk._beacon._marker, 'beacon disappears');
        if (!GLib.getenv('PT_BINARY'))
            return;
        const app = 'com.heidrickla.LinuxPowerToys';
        const bin = GLib.getenv('PT_BINARY');
        const launch = (...args) => {
            const child = Gio.Subprocess.new([bin, ...args], Gio.SubprocessFlags.NONE);
            this.processes.push(child);
        };
        const focus = title => until(() => {
            const w = global.display.focus_window;
            return w?.get_gtk_application_id() === app && w.get_title() === title && w;
        }, title);
        const capture = async (w, name) => {
            // Only the synthetic test window. Nothing calls this in a real session.
            await pause(250);
            const area = w.get_frame_rect();
            const [content, scale] = await new Shell.Screenshot().screenshot_stage_to_content();
            const stream = Gio.MemoryOutputStream.new_resizable();
            await Shell.Screenshot.composite_to_stream(content.get_texture(),
                area.x * scale, area.y * scale, area.width * scale, area.height * scale,
                scale, null, 0, 0, 1, stream);
            stream.close(null);
            GLib.file_set_contents(GLib.getenv('PT_LAB') + '/' + name + '.png',
                stream.steal_as_bytes().get_data());
        };

        const paste = async text => {
            clipboard.set_text(St.ClipboardType.CLIPBOARD, text);
            await pause(110);
            await chord(29, 47);
            await pause(230);
        };
        const clickAt = async (win, x, y) => {
            const rect = win.get_frame_rect();
            motion(rect.x + x, rect.y + y);
            await pause(90);
            click(Clutter.ButtonState.PRESSED);
            await pause(90);
            click(Clutter.ButtonState.RELEASED);
            await pause(380);
        };
        if (GLib.getenv('PT_LOGIN') === '1') {
            await testLogin({check, processes: this.processes, chord, focus, launch,
                capture, clickAt, read, paste, pause, until});
            return;
        }
        if (GLib.getenv('PT_LOGIN') === '2') {
            await testSpan({check, fixture, status, until, one, rect, launch, focus, chord,
                clickAt, capture, pause, motion, desk, left, right, setMirror});
            return;
        }
        launch('desk');
        const main = await focus('Linux PowerToys');
        await pause(550);
        check('app excludes itself from candidates', status().windows.length === 2);
        let denied = false;
        try {
            await Gio.DBus.session.call('org.gnome.Shell', '/com/heidrickla/LinuxPowerToys/Desk',
                app + '.Desk', 'Command', new GLib.Variant('(s)', ['{"op":"status"}']),
                new GLib.VariantType('(s)'), Gio.DBusCallFlags.NONE, 2500, null);
        } catch (error) {
            denied = error.message.includes('unlocked desktop');
            if (!denied)
                throw error;
        }
        check('other D-Bus clients cannot request window titles', denied);
        motion(18, 420);
        const hit = (x, y) => clickAt(main, x, y);
        // Default GTK scale and fonts in this disposable session.
        await hit(851, 573); // Auto-fill
        motion(18, 420);
        await capture(main, 'desk');
        await hit(1042, 572); // Apply
        await until(() => original.every(w => rect(one(w.id)) !== rect(w)), 'GTK Apply layout');
        check('GTK sends both windows to zones on the first display',
            original.every(w => one(w.id).monitor === left.index));
        await pause(420);
        if (global.display.focus_window !== main)
            main.activate(global.get_current_time());
        await pause(210);
        await chord(29, 44);
        await until(() => original.every(w => rect(one(w.id)) === rect(w)), 'Ctrl Z from GTK');
        check('Ctrl Z restores both windows', !Main.modalCount);
        await pause(580);
        await hit(1040, 110); // Save
        const prefs = GLib.get_user_config_dir() + '/linux-powertoys/';
        const json = name => JSON.parse(new TextDecoder().decode(GLib.file_get_contents(prefs + name)[1]));
        const layout = json('desk.json');
        check('saved layout includes both displays',
            layout.screens.map(d => d.connector).join() === [left.connector, right.connector].join());
        await hit(1044, 797); // Save as preset
        const dialog = await until(() => global.display.focus_window?.get_title() === 'Save desk',
            'Save desk dialog');
        await chord(17); // w
        await chord(24); // o
        await chord(19); // r
        await chord(37); // k
        await chord(28);
        await pause(200);
        await until(() => global.display.focus_window?.get_title() === 'Linux PowerToys',
            'preset saved on Enter');
        const presets = json('profiles.json');
        check('presets record app IDs without window titles', dialog && presets.length === 1 &&
            presets[0].name === 'work' &&
            original.every(w => presets[0].apps.flat().includes(w.app) &&
                !JSON.stringify(presets).includes(w.title)));
        await focus('Linux PowerToys');
        await hit(1029,497); // Edit zones
        const editor = await until(() => global.display.focus_window?.get_title() === 'Edit zones' &&
            global.display.focus_window, 'custom zone editor');
        await pause(350);
        const bounds = editor.get_frame_rect();
        const at = (x,y) => motion(bounds.x+x, bounds.y+y);
        const edit = async (x,y) => {
            at(x,y);
            await pause(90);
            click(Clutter.ButtonState.PRESSED);
            await pause(80);
            click(Clutter.ButtonState.RELEASED);
            await pause(190);
        };
        await edit(699, bounds.height-117);
        await edit(558, bounds.height-117);
        at(479, 161);
        await pause(95);
        click(Clutter.ButtonState.PRESSED);
        await pause(100);
        at(402,161);
        await pause(120);
        click(Clutter.ButtonState.RELEASED);
        await pause(220);
        motion(18, 420);
        await capture(editor,'editor');
        await chord(29,28);
        await focus('Linux PowerToys');
        await pause(280);
        await hit(1040,110);
        const custom = json('desk.json');
        const zones = custom.screens[0].zones;
        check('edited layout saves five slots and keeps second screen intact',
            zones.length === 5 && zones[0].width < 6000 && zones[2].x === 6200 &&
            JSON.stringify(custom.screens[1]) === JSON.stringify(layout.screens[1]));
        const testWindow = global.get_window_actors().map(actor => actor.meta_window)
            .find(w => w?.get_stable_sequence() === a.id);
        testWindow.activate(global.get_current_time());
        await until(() => global.display.focus_window === testWindow,'focus fixture');
        await chord(125,56,44);
        if (one(a.id).monitor !== left.index)
            await chord(15);
        await chord(6); // zone 5
        const gap = custom.gap;
        const x = n => left.x+gap+Math.round((left.width-gap)*n/10000);
        const y = n => left.y+gap+Math.round((left.height-gap)*n/10000);
        const targetFrame=[x(3100),y(5000),x(6200)-x(3100)-gap,y(10000)-y(5000)-gap].join();
        await until(() => rect(one(a.id))===targetFrame,'GNOME applies zone 5');
        check('saved custom zone snaps to exact work-area coordinates', !Main.modalCount);
        await chord(125,56,22);
        await until(() => rect(one(a.id)) === rect(a), 'undo custom placement');
        main.activate(global.get_current_time());
        await focus('Linux PowerToys');
        await pause(250);
        await chord(29, 37);
        const run = await focus('PowerToys Run');
        await capture(run, 'launcher');
        await chord(1);
        await focus('Linux PowerToys');
        check('Ctrl K and Escape return to app', !Main.modalCount);
        await chord(29, 36); // Ctrl J
        const shelf = await focus('File shelf');
        await pause(320);
        const target = shelf.get_frame_rect();
        const shelfPin = async () => {
            motion(target.x + target.width - 91, target.y + 28);
            await pause(100);
            click(Clutter.ButtonState.PRESSED);
            await pause(85);
            click(Clutter.ButtonState.RELEASED);
            await pause(120);
        };
        await shelfPin();
        check('shelf pins itself without a global grab', shelf.is_above() && !Main.modalCount);
        // Two presses at one location exercise the title bar's multi-click behavior.
        await shelfPin();
        await pause(420);
        check('second click unpins at a stationary pointer', !shelf.is_above());
        check('shelf is not a layout target', status().windows.length === 2);
        await chord(29,17);
        await focus('Linux PowerToys');
        await chord(29, 37);
        await focus('PowerToys Run');
        await paste('2.5 Gbps to MB/s');
        await chord(28);
        check('launcher copies a converted result', await read() === '312.5 MB/s');
        await paste(':format json');
        const input = '{"project":"Linux PowerToys","displays":2,"tools":["Layout","File shelf","Screen ruler"]}';
        clipboard.set_text(St.ClipboardType.CLIPBOARD, input);
        await pause(135);
        await chord(28);
        await pause(350);
        check('preview leaves source JSON on clipboard', await read() === input);
        await capture(await focus('PowerToys Run'), 'quick-format');
        await chord(29,28);
        check('Ctrl Enter copies formatted JSON', await read() === JSON.stringify(JSON.parse(input), null, 2));
        await chord(1);
        await focus('Linux PowerToys');
        launch('diff');
        await pause(550);
        const sample = '[workspace]\ndisplay = "HDMI-1"\nlayout  = "columns"\ngap     = 8\n\n[shortcuts]\npalette = "Ctrl+Alt+Space"\n';
        const updated = sample.replace('columns', 'main + stack').replace('= 8', '= 12') + 'ruler   = "Super+Alt+R"\n';
        await hit(414, 247);
        await paste(sample);
        await hit(837, 247);
        await paste(updated);
        motion(18, 420);
        await capture(main, 'compare');
        await hit(1040, 470);
        const patch = await read();
        check('copied diff has exact change lines',
            patch?.startsWith('--- before\n+++ after\n') &&
            patch.includes('-layout  = "columns"\n') &&
            patch.includes('+layout  = "main + stack"\n'));
        await chord(29, 17);
        await until(() => !global.get_window_actors().some(a =>
            a.meta_window.get_gtk_application_id() === app), 'application exits');
        check('last window closes without a stray tool window', true);
    }
}
