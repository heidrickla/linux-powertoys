//! GNOME integration is additive. The two arrays can also be edited by Settings.
use super::*;
use gtk::{gio, glib, prelude::*};

pub const EXT: &str = "linux-powertoys@heidrickla";
const KEYS: &str = "org.gnome.settings-daemon.plugins.media-keys";
const CUSTOM: &str = "org.gnome.settings-daemon.plugins.media-keys.custom-keybinding";
const HOTKEY: &str = "<Control><Alt>space";
const ALTERNATE: &str = "<Super><Alt>space";
const KEY_PATH: &str =
    "/org/gnome/settings-daemon/plugins/media-keys/custom-keybindings/linux-powertoys/";
const CUSTOMS: &str = "custom-keybindings";
const ENABLED: &str = "enabled-extensions";

fn settings(schema: &str, path: Option<&str>, required: &[&str]) -> Result<gio::Settings> {
    let schema = gio::SettingsSchemaSource::default()
        .and_then(|s| s.lookup(schema, true))
        .ok_or_else(|| format!("Missing GNOME settings schema {schema}"))?;
    if required.iter().any(|key| !schema.has_key(key)) {
        return Err("This GNOME version lacks required desktop settings.".into());
    }
    Ok(gio::Settings::new_full(
        &schema,
        gio::SettingsBackend::NONE,
        path,
    ))
}
fn list(settings: &gio::Settings, key: &str) -> Vec<String> {
    settings.strv(key).iter().map(ToString::to_string).collect()
}
fn present(settings: &gio::Settings, key: &str, id: &str) -> bool {
    settings.strv(key).iter().any(|s| s.as_str() == id)
}
fn space_shortcut(accelerator: &str) -> Option<&'static str> {
    // Installation also runs without a display, before GTK can parse accelerators.
    let lower = accelerator.to_ascii_lowercase();
    match lower.strip_suffix("space")? {
        "<primary><alt>" | "<ctrl><alt>" | "<control><alt>" | "<alt><primary>" | "<alt><ctrl>"
        | "<alt><control>" => Some(HOTKEY),
        "<super><alt>" | "<alt><super>" | "<mod4><alt>" | "<alt><mod4>" => Some(ALTERNATE),
        _ => None,
    }
}
fn custom(path: &str) -> Result<gio::Settings> {
    if !path.starts_with('/')
        || !path.ends_with('/')
        || path.contains("//")
        || !path
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"/_-".contains(&b))
    {
        return Err("An existing GNOME keybinding has an invalid path.".into());
    }
    settings(CUSTOM, Some(path), &["name", "command", "binding"])
}
// Applications registering through the global shortcuts portal do not appear
// in the media keys schema. Only the "shortcuts" string arrays are bindings.
type Used = std::collections::HashSet<&'static str>;
type Shortcut = (String, std::collections::HashMap<String, glib::Variant>);

fn add_portal_bindings(used: &mut Used, entries: &glib::Variant) -> Result<()> {
    let entries = entries
        .get::<Vec<Shortcut>>()
        .ok_or("Unknown GNOME shortcut format.")?;
    for (_, fields) in entries {
        if let Some(bindings) = fields.get("shortcuts") {
            used.extend(
                bindings
                    .get::<Vec<String>>()
                    .ok_or("Unknown GNOME binding format.")?
                    .iter()
                    .filter_map(|s| space_shortcut(s)),
            );
        }
    }
    Ok(())
}

fn occupied(media: &gio::Settings) -> Result<Used> {
    let mut used = Used::new();
    for path in list(media, CUSTOMS) {
        if path != KEY_PATH {
            used.extend(space_shortcut(&custom(&path)?.string("binding")));
        }
    }
    const GLOBAL: &str = "org.gnome.settings-daemon.global-shortcuts";
    if let Ok(portal) = settings(GLOBAL, None, &["applications"]) {
        for app in list(&portal, "applications") {
            if !gio::Application::id_is_valid(&app) {
                return Err("Invalid global shortcut application ID.".into());
            }
            let path = format!("/org/gnome/settings-daemon/global-shortcuts/{app}/");
            let group = settings(
                "org.gnome.settings-daemon.global-shortcuts.application",
                Some(&path),
                &["shortcuts"],
            )?;
            add_portal_bindings(&mut used, &group.value("shortcuts"))?;
        }
    }
    for name in [
        KEYS,
        "org.gnome.desktop.wm.keybindings",
        "org.gnome.shell.keybindings",
        "org.gnome.mutter.keybindings",
        "org.gnome.mutter.wayland.keybindings",
    ] {
        let Ok(group) = settings(name, None, &[]) else {
            continue;
        };
        let Some(schema) = group.settings_schema() else {
            continue;
        };
        for k in schema.list_keys() {
            let v = group.value(&k);
            used.extend(v.str().and_then(space_shortcut));
            if let Some(bindings) = v.get::<Vec<String>>() {
                used.extend(bindings.iter().filter_map(|s| space_shortcut(s)));
            }
        }
    }
    Ok(used)
}

fn available(used: &Used) -> Option<&'static str> {
    [HOTKEY, ALTERNATE].into_iter().find(|k| !used.contains(k))
}

/// The guide is opened by a GTK application. Look up customizations every time
/// it is shown, including changes made while the app was open.
pub(crate) fn launcher_label() -> Option<String> {
    let path = glib::home_dir().join(".local/bin/linux-powertoys");
    let desktop = Desktop::new(&path).ok()?;
    let binding = desktop.binding()?;
    // Keep modifier order consistent with the other desktop shortcuts.
    match space_shortcut(&binding) {
        Some(HOTKEY) => Some("Ctrl Alt Space".into()),
        Some(ALTERNATE) => Some("Super Alt Space".into()),
        _ => {
            let (key, modifiers) = gtk::accelerator_parse(&binding)?;
            Some(gtk::accelerator_get_label(key, modifiers).replace('+', " "))
        }
    }
}

pub struct Desktop {
    shell: gio::Settings,
    media: gio::Settings,
    key: gio::Settings,
    command: String,
}
struct Change {
    target: gio::Settings,
    name: &'static str,
    before: Option<glib::Variant>,
    after: Option<glib::Variant>,
}
#[derive(Default)]
pub struct Changes(Vec<Change>);
impl Changes {
    fn put(
        &mut self,
        settings: &gio::Settings,
        name: &'static str,
        value: Option<glib::Variant>,
    ) -> Result<()> {
        let before = settings.user_value(name);
        if before == value {
            return Ok(());
        }
        if !settings.is_writable(name) {
            return Err(format!("GNOME setting {name} is locked.").into());
        }
        self.0.push(Change {
            target: settings.clone(),
            name,
            before,
            after: value,
        });
        Ok(())
    }
    fn membership(
        &mut self,
        settings: &gio::Settings,
        key: &'static str,
        id: &str,
        add: bool,
    ) -> Result<()> {
        let mut items = list(settings, key);
        if add == items.iter().any(|v| v == id) {
            return Ok(());
        }
        items.retain(|s| s != id);
        if add {
            items.push(id.into());
        }
        let value = items.to_variant();
        let value = if !add && settings.default_value(key) == Some(value.clone()) {
            None
        } else {
            Some(value)
        };
        self.put(settings, key, value)
    }
    pub fn apply(&self, count: &mut usize) -> Result<()> {
        for item in &self.0 {
            if item.target.user_value(item.name) != item.before {
                return Err(format!(
                    "GNOME setting {} changed during installation. Please retry.",
                    item.name
                )
                .into());
            }
            if let Some(v) = item.after.as_ref() {
                item.target.set_value(item.name, v)?;
            } else {
                item.target.reset(item.name);
            }
            *count += 1;
        }
        gio::Settings::sync();
        for item in &self.0 {
            if item.target.user_value(item.name) != item.after {
                return Err(format!("Could not verify GNOME setting {}.", item.name).into());
            }
        }
        Ok(())
    }
    pub fn rollback(&self, count: usize) {
        for item in self.0[..count].iter().rev() {
            if item.target.user_value(item.name) == item.after {
                if let Some(v) = item.before.as_ref() {
                    let _ = item.target.set_value(item.name, v);
                } else {
                    item.target.reset(item.name);
                }
            }
        }
        gio::Settings::sync();
    }
}
impl Desktop {
    pub fn new(path: &Path) -> Result<Self> {
        let exe = glib::shell_quote(path);
        let name = exe.to_str().ok_or("Choose a UTF-8 home directory.")?;
        Ok(Self {
            shell: settings(
                "org.gnome.shell",
                None,
                &[ENABLED, "disabled-extensions", "disable-user-extensions"],
            )?,
            media: settings(KEYS, None, &[CUSTOMS])?,
            key: custom(KEY_PATH)?,
            command: format!("{name} run"),
        })
    }
    pub fn plan(
        &self,
        original: Option<&Manifest>,
        pending: Option<&Manifest>,
        new: &mut Manifest,
        remove: bool,
    ) -> Result<Changes> {
        let mut changes = Changes::default();
        let initial = original.is_none();
        let owner = original.or(pending);
        let managed = owner.is_some_and(|m| m.launcher);
        let used = present(&self.media, CUSTOMS, KEY_PATH);
        if remove {
            if managed
                && (self.key.string("command").as_str() == self.command
                    || (initial && self.key.user_value("command").is_none() && !used))
            {
                changes.membership(&self.media, CUSTOMS, KEY_PATH, false)?;
                for k in ["name", "command", "binding"] {
                    changes.put(&self.key, k, None)?;
                }
            }
            if owner.is_some_and(|m| m.extension) {
                changes.membership(&self.shell, ENABLED, EXT, false)?;
            }
            return Ok(changes);
        }
        if !initial {
            new.launcher = managed;
            new.alternate = owner.is_some_and(|m| m.alternate);
            new.extension = owner.is_some_and(|m| m.extension);
            return Ok(changes);
        }
        if let Some(prior) = pending {
            new.launcher = prior.launcher;
            new.extension = prior.extension;
            new.alternate = prior.alternate;
            if prior.launcher {
                let shortcut = if prior.alternate { ALTERNATE } else { HOTKEY };
                if occupied(&self.media)?.contains(shortcut) {
                    return Err(
                        "The launcher shortcut was taken during the interrupted installation."
                            .into(),
                    );
                }
                for (field, wanted) in [
                    ("name", "PowerToys Run"),
                    ("command", self.command.as_str()),
                    ("binding", shortcut),
                ] {
                    if self
                        .key
                        .user_value(field)
                        .is_some_and(|v| v.str() != Some(wanted))
                    {
                        return Err(
                            "PowerToys shortcut changed during the interrupted installation."
                                .into(),
                        );
                    }
                }
                self.bind(&mut changes, shortcut)?;
            }
            if prior.extension && !present(&self.shell, "disabled-extensions", EXT) {
                changes.membership(&self.shell, ENABLED, EXT, true)?;
            }
            return Ok(changes);
        }
        if used
            || ["name", "command", "binding"]
                .iter()
                .any(|k| self.key.user_value(k).is_some())
        {
            return Err(
                "A launcher already occupies the PowerToys settings path. No changes made.".into(),
            );
        }
        if let Some(key) = available(&occupied(&self.media)?) {
            self.bind(&mut changes, key)?;
            new.launcher = true;
            new.alternate = key == ALTERNATE;
        } else {
            println!("Both shortcuts are busy. Use PowerToys Run from the application menu.");
        }
        if !present(&self.shell, "disabled-extensions", EXT) && !present(&self.shell, ENABLED, EXT)
        {
            changes.membership(&self.shell, ENABLED, EXT, true)?;
            new.extension = true;
        }
        Ok(changes)
    }
    fn bind(&self, changes: &mut Changes, shortcut: &str) -> Result<()> {
        changes.put(&self.key, "name", Some("PowerToys Run".to_variant()))?;
        changes.put(&self.key, "command", Some(self.command.to_variant()))?;
        changes.put(&self.key, "binding", Some(shortcut.to_variant()))?;
        changes.membership(&self.media, CUSTOMS, KEY_PATH, true)
    }
    fn binding(&self) -> Option<String> {
        if !present(&self.media, CUSTOMS, KEY_PATH)
            || self.key.string("command").as_str() != self.command
        {
            return None;
        }
        let binding = self.key.string("binding");
        (!binding.is_empty()).then(|| binding.to_string())
    }
    pub fn status(&self) {
        match self.binding() {
            Some(binding) => {
                let conflict = space_shortcut(&binding)
                    .is_some_and(|k| occupied(&self.media).is_ok_and(|used| used.contains(k)));
                println!(
                    "PowerToys Run: {binding}{}",
                    if conflict {
                        " (also assigned elsewhere)"
                    } else {
                        ""
                    }
                );
            }
            None => println!("PowerToys Run: no managed shortcut"),
        }
        let enabled = present(&self.shell, ENABLED, EXT)
            && !present(&self.shell, "disabled-extensions", EXT)
            && !self.shell.boolean("disable-user-extensions");
        let ready = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE)
            .and_then(|bus| {
                bus.call_sync(
                    Some(crate::bridge::SHELL),
                    crate::bridge::PATH,
                    "org.freedesktop.DBus.Introspectable",
                    "Introspect",
                    None,
                    None,
                    gio::DBusCallFlags::NO_AUTO_START,
                    1600,
                    gio::Cancellable::NONE,
                )
            })
            .ok()
            .and_then(|v| v.get::<(String,)>())
            .is_some_and(|(xml,)| xml.contains(crate::bridge::INTERFACE));
        println!(
            "GNOME window controls: {}",
            if ready {
                "loaded"
            } else if enabled {
                "enabled for next login"
            } else {
                "disabled in GNOME Extensions"
            }
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn read_only_accelerators_from_portal_entries() {
        let row: Shortcut = (
            "action".into(),
            [
                ("description".into(), ALTERNATE.to_variant()),
                (
                    "shortcuts".into(),
                    ["<Alt><Primary>space", "<Shift>F2"].to_variant(),
                ),
            ]
            .into(),
        );
        let mut used = Used::new();
        assert_eq!(available(&used), Some(HOTKEY));
        add_portal_bindings(&mut used, &vec![row].to_variant()).unwrap();
        assert_eq!(available(&used), Some(ALTERNATE));
        used.extend(space_shortcut("<Alt><Super>space"));
        assert_eq!(available(&used), None);
        assert!(add_portal_bindings(&mut used, &true.to_variant()).is_err());
    }
    #[test]
    fn recognize_desktop_shortcut_aliases() {
        for s in [
            "<Ctrl><Alt>space",
            "<Alt><Primary>Space",
            HOTKEY,
            "<Alt><Control>space",
        ] {
            assert_eq!(space_shortcut(s), Some(HOTKEY));
        }
        for s in [
            "<Super>space",
            "<Ctrl><Alt>BackSpace",
            "<Control><Alt><Shift>space",
        ] {
            assert_eq!(space_shortcut(s), None);
        }
    }
}
