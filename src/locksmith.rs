use crate::common::*;
use file_lab::{CancellationToken, find_holders};
use gtk::{gio, glib, prelude::*};
use std::{cell::RefCell, path::PathBuf, rc::Rc};

pub struct Locksmith {
    page: BoxUi,
    controls: BoxUi,
    stop: gtk::Button,
    status: gtk::Label,
    results: BoxUi,
    job: RefCell<Option<CancellationToken>>,
}
impl Drop for Locksmith {
    fn drop(&mut self) {
        if let Some(job) = self.job.take() {
            job.cancel();
        }
    }
}
impl Locksmith {
    pub fn new() -> Rc<Self> {
        let (p, _) = page(
            "File Locksmith",
            "Find visible processes holding an exact local file or folder open. A handle is not necessarily a lock.",
        );
        let controls = row(8);
        let file = button("Choose file", "primary");
        let folder = button("Choose folder", "");
        controls.append(&file);
        controls.append(&folder);
        let top = row(8);
        top.append(&controls);
        let stop = button("Cancel scan", "");
        stop.set_sensitive(false);
        top.append(&stop);
        p.append(&top);
        let status = body("No selection. No process is stopped or changed.");
        status.set_max_width_chars(100);
        p.append(&status);
        let results = col(8);
        p.append(&results);
        let state = Rc::new(Self {
            page: wrapped(&p),
            controls,
            stop,
            status,
            results,
            job: Default::default(),
        });
        for (button, is_folder) in [(file, false), (folder, true)] {
            button.connect_clicked(glib::clone!(
                #[weak]
                state,
                move |_| {
                    let parent = state.page.root().and_downcast::<gtk::Window>();
                    let dialog = gtk::FileDialog::builder()
                        .title("Choose a local file or folder")
                        .build();
                    glib::spawn_future_local(glib::clone!(
                        #[weak]
                        state,
                        async move {
                            match if is_folder {
                                dialog.select_folder_future(parent.as_ref()).await
                            } else {
                                dialog.open_future(parent.as_ref()).await
                            } {
                                Ok(file) => {
                                    if let Some(path) = file.path() {
                                        state.scan(path);
                                    } else {
                                        state.status.set_text("Choose a local selection.");
                                    }
                                }
                                Err(e) if e.matches(gtk::DialogError::Dismissed) => (),
                                Err(e) => state.status.set_text(e.message()),
                            }
                        }
                    ));
                }
            ));
        }
        state.stop.connect_clicked(glib::clone!(
            #[weak]
            state,
            move |_| {
                if let Some(job) = state.job.borrow().as_ref() {
                    job.cancel();
                    state.status.set_text("Cancelling…");
                }
            }
        ));
        state
    }
    pub fn page(&self) -> BoxUi {
        self.page.clone()
    }
    fn scan(self: &Rc<Self>, path: PathBuf) {
        if self.job.borrow().is_some() {
            return;
        }
        self.controls.set_sensitive(false);
        self.stop.set_sensitive(true);
        while let Some(child) = self.results.first_child() {
            self.results.remove(&child);
        }
        self.status.set_text("Inspecting visible file handles…");
        let job = CancellationToken::new();
        self.job.replace(Some(job.clone()));
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let result = gio::spawn_blocking(move || find_holders(&path, &job)).await;
            let Some(state) = weak.upgrade() else {
                return;
            };
            state.controls.set_sensitive(true);
            state.stop.set_sensitive(false);
            state.job.take();
            match result {
                Ok(Ok(report)) => {
                    state.status.set_text(&format!("{} matching processes; {} descriptors examined; {} inaccessible processes. {} Results are a snapshot, not proof that the object is unlocked.", report.holders.len(), report.examined, report.inaccessible, if report.limited {"Scan limit reached; partial results."} else {""}));
                    let group = section("Visible open handles");
                    for holder in report.holders {
                        let line_row = row(8);
                        line_row.append(&line(&holder.name, ""));
                        line_row.append(&label(
                            &format!("PID {} · {} handles", holder.pid, holder.handles),
                            "muted",
                        ));
                        group.append(&line_row);
                    }
                    state.results.append(&group);
                    let locks = section("Visible kernel locks and requests");
                    if report.locks_unavailable {
                        locks.append(&body(
                            "Kernel lock records could not be read; lock status is unknown.",
                        ));
                    } else if report.locks.is_empty() {
                        locks.append(&body("No matching kernel locks visible. Other mechanisms or namespaces may still hold the file."));
                    } else {
                        for lock in report.locks {
                            let pid = lock
                                .pid
                                .map(|pid| format!("PID {pid}"))
                                .unwrap_or_else(|| "PID unavailable".into());
                            locks.append(&label(
                                &format!(
                                    "{} {} · {} · {}",
                                    lock.kind,
                                    lock.access,
                                    pid,
                                    if lock.waiting { "Waiting" } else { "Held" }
                                ),
                                "",
                            ));
                        }
                    }
                    state.results.append(&locks);
                }
                Ok(Err(e)) => state.status.set_text(&e.to_string()),
                Err(_) => state.status.set_text("Scan worker failed."),
            }
        });
    }
}
