# Installation and upgrades

If the desk says “Window controls are offline” after installation, sign out and back in once and enable Linux PowerToys in Extensions. Run `doctor` to see the shortcut and companion status. The installer checks GNOME keybindings and shortcuts registered through the desktop portal. If both shortcuts are taken, choose a shortcut in GNOME Settings for `~/.local/bin/linux-powertoys run` using the full path.

Run `install` again from a new build to upgrade. Close PowerToys first. The installer checks its receipt under the user data directory and leaves changed or unrelated files alone. Run `~/.local/bin/linux-powertoys uninstall` to remove the app, launcher shortcut, menu entry, Files actions and companion. Saved desks and preferences remain.
