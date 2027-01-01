// Exercises the installed GTK app and Shell extension on a private dual-input desktop.
import GLib from 'gi://GLib';
import * as Main from 'resource:///org/gnome/shell/ui/main.js';

export async function testSpan({check, fixture, status, until, one, rect, launch, focus,
    chord, clickAt, capture, pause, motion, desk, left, right, setMirror}) {
    const prefs = GLib.build_filenamev([GLib.get_user_config_dir(), 'linux-powertoys']);
    const read = name => JSON.parse(new TextDecoder().decode(
        GLib.file_get_contents(prefs + '/' + name + '.json')[1]));
    const activate = async w => {
        w.activate(global.get_current_time());
        await until(() => global.display.focus_window === w, 'active test window');
        await pause(150);
    };
    const start = async () => {
        launch('desk');
        const main = await focus('Linux PowerToys');
        await pause(650);
        return main;
    };
    const close = async () => {
        await chord(29, 17);
        await until(() => !global.get_window_actors().some(a =>
            a.meta_window.get_gtk_application_id() === 'com.heidrickla.LinuxPowerToys'), 'PowerToys closed');
        await pause(280);
    };

    fixture('Browser', 'Documentation');
    await until(() => status().windows.length === 3, 'three GTK fixtures');
    await pause(400);
    const initial = status().windows;
    const restored = () => initial.every(w => rect(one(w.id)) === rect(w));
    const x = left.x;
    const width = left.width + right.width;
    const y = Math.max(left.y, right.y);
    const height = Math.min(left.y + left.height, right.y + right.height) - y;
    check('adjacent inputs, primary panel respected', right.x === x + left.width &&
        left.width === right.width && left.y !== right.y && status().supports_span);

    let main = await start();
    const hit = (a, b) => clickAt(main, a, b);
    const save = async () => {
        await hit(1040, 110);
        return read('desk');
    };
    await hit(500, 184);
    await hit(850, 574);
    motion(20, 380);
    await capture(main, 'span');
    const saved = await save();
    let rejected = false;
    try {
        desk._command({op:'place', moves: [
            {id:initial[0].id, connector:left.connector, right:right.connector, zone:saved.span.zones[0], gap:saved.gap},
            {id:initial[1].id, connector:left.connector, right:'unplugged', zone:saved.span.zones[1], gap:saved.gap},
        ]});
    } catch {
        rejected = true;
    }
    check('stale pair leaves the whole batch alone', rejected && restored() && !status().undo);
    check('one shared canvas keeps the two original layouts',
        saved.span?.connector === left.connector && saved.span.right === right.connector &&
        saved.span.zones.length === 3 && saved.screens.map(s => s.zones.length).join() === '3,2');
    const gap = saved.gap;
    const edge = n => x + gap + Math.round(n * (width - gap) / 3);
    const expected = [0,1,2].map(n =>
        [edge(n), y + gap, edge(n+1) - edge(n) - gap, height - 2 * gap].join());
    const actual = () => status().windows.sort((a, b) => a.x - b.x).map(rect);
    await hit(1040, 574);
    await pause(850);
    check('three equal window frames at ' + width + ' px ' + actual().join(' / '),
        expected.join() === actual().join() && status().undo);
    await capture(main, 'applied');
    if (global.display.focus_window !== main)
        await activate(main);
    await chord(29, 44);
    await until(restored, 'Ctrl Z restores the three windows');
    check('one undo restores all three', !status().undo);
    await pause(540);
    await hit(1044, 797);
    await until(() => global.display.focus_window?.get_title() === 'Save desk', 'save dialog');
    await chord(20);
    await chord(28);
    await focus('Linux PowerToys');
    await until(() => read('profiles')[0]?.name === 't', 'save profile');
    const [profile] = read('profiles');
    check('saved spanning profile binds one app per slot', profile.apps.length === 1 &&
        profile.apps[0].length === 3 && initial.every(w => profile.apps[0].includes(w.app)));
    await close();
    const testWindow = global.display.focus_window;
    const id = testWindow.get_stable_sequence();
    for (const n of [2,1,0]) {
        await chord(125,56,44);
        const buttons = desk._overlay?.get_children().filter(b => b.has_style_class_name('pt-zone'));
        check('one row of keys 1 to 3 before key ' + (n + 1), buttons?.length === 3 &&
            buttons.map(b => b.label).join() === '1,2,3' &&
            buttons.every((b, i) => [b.x,b.y,b.width,b.height].join() === expected[i]));
        await chord(n + 2);
        await until(() => rect(one(id)) === expected[n], 'picker zone ' + (n + 1));
        check('snap to ' + (n + 1), !Main.modalCount &&
            (n !== 1 || (one(id).x < right.x && one(id).x + one(id).width > right.x)));
    }
    for (let n = 0; n < 3; ++n) {
        await chord(125,56,22);
        await pause(220);
    }
    check('picker undo restores all bounds', restored() && !status().undo);
    main = await start();
    await hit(850, 574);
    await hit(1040, 574);
    await pause(850);
    check('restart restores the combined canvas', expected.join() === actual().join());
    await activate(main);
    await chord(29,44);
    await until(restored, 'undo after resume');
    await pause(500);
    await hit(500,184);
    const separate = await save();
    check('separate displays restores original shapes',
        !separate.span && JSON.stringify(separate.screens) === JSON.stringify(saved.screens));
    if (GLib.getenv('PT_MIRROR') === '1') {
        // Add the slow copy as its own third screen while the editor is open.
        // The app must notice without a page switch or a manual refresh.
        await setMirror(false);
        await until(() => status().monitors.length === 3, 'third output');
        await pause(650);
        await activate(main);
        const unplugged = await save();
        check('open desk notices an unmirrored output',
            unplugged.screens.map(s => s.connector).join() === 'Meta-0,Meta-2,Meta-1');
        await setMirror(true);
        await until(() => status().monitors.length === 2, 'mirror restored');
        await pause(650);
        await activate(main);
        await hit(500, 184);
        const combined = await save();
        check('open desk recombines the pair without losing separate layouts',
            combined.span?.connector === left.connector && combined.span.right === right.connector &&
            JSON.stringify(combined.screens) === JSON.stringify(unplugged.screens));
        await capture(main, 'reconnected');
    }
    await close();
    check('no fixture left moved', restored());
}
