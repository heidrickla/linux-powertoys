#![forbid(unsafe_code)]
mod awake;
mod bridge;
mod cleanup;
mod clocks;
mod color;
mod common;
mod compare;
mod desk;
mod disk;
mod files;
mod focus;
mod guide;
mod install;
mod latest;
mod launcher;
mod layout;
mod light_switch;
mod locksmith;
mod media;
mod mouse_pair;
mod mouse_session;
mod mouse_share;
mod ocr;
mod power_display;
mod qr;
mod screenshot;
mod shelf;
mod studio;
mod theme;
mod ui;
mod usb_ip;
mod usb_ip_backend;
mod workbench;
mod zoom;

use gtk::{gio, glib, prelude::*};
use std::{cell::OnceCell, rc::Rc};

fn main() -> glib::ExitCode {
    let args: Vec<_> = std::env::args_os().collect();
    match args.get(1).and_then(|a| a.to_str()) {
        Some("--mouse-session-worker") => {
            return if let Err(e) = mouse_session::worker(&args) {
                eprintln!("Mouse sharing: {e}");
                glib::ExitCode::FAILURE
            } else {
                glib::ExitCode::SUCCESS
            };
        }
        Some(action @ ("install" | "uninstall" | "doctor")) if args.len() == 2 => {
            if let Err(e) = install::run(action) {
                eprintln!("Linux PowerToys: {e}");
                return glib::ExitCode::FAILURE;
            }
            return glib::ExitCode::SUCCESS;
        }
        Some("--help" | "-h") => {
            println!(
                "Linux PowerToys {}\n\nUsage: linux-powertoys [tool]\n",
                env!("CARGO_PKG_VERSION")
            );
            for t in ui::TOOLS {
                println!("  {:10} {}", t.id, t.name);
            }
            println!(
                "  ruler      Measure a rectangle\n  pointer    Locate the pointer\n  guide      Open searchable shortcut overlay\n\nPass paths after files or shelf to add local items.\n\nUser setup: install, doctor, uninstall"
            );
            return glib::ExitCode::SUCCESS;
        }
        Some("--version" | "-V") => {
            println!("linux-powertoys {}", env!("CARGO_PKG_VERSION"));
            return glib::ExitCode::SUCCESS;
        }
        _ => (),
    }
    let state = Rc::new(OnceCell::<Rc<ui::App>>::new());
    let app = gtk::Application::builder()
        .application_id(common::ID)
        .flags(gio::ApplicationFlags::HANDLES_COMMAND_LINE)
        .build();
    app.connect_startup(glib::clone!(
        #[strong]
        state,
        move |gtk| {
            glib::set_application_name("Linux PowerToys");
            let view = state.get_or_init(|| ui::App::new(gtk)).clone();
            let focus = gio::SimpleAction::new("focus", None);
            focus.connect_activate(glib::clone!(
                #[weak]
                view,
                move |_, _| view.open("focus")
            ));
            gtk.add_action(&focus);
        }
    ));
    app.connect_activate(glib::clone!(
        #[strong]
        state,
        move |_| state.get().unwrap().open("desk")
    ));
    app.connect_command_line(move |_, line| state.get().unwrap().command(line));
    app.run()
}
