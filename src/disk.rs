use crate::common::*;
use file_lab::{CancellationToken, UsageReport, scan_usage};
use gtk::{gio, glib, prelude::*};
use std::{cell::RefCell, path::PathBuf, rc::Rc};

pub struct Disk {
    page: BoxUi,
    results: BoxUi,
    status: gtk::Label,
    choose: gtk::Button,
    stop: gtk::Button,
    job: RefCell<Option<CancellationToken>>,
}
impl Drop for Disk {
    fn drop(&mut self) {
        if let Some(cancel) = self.job.take() {
            cancel.cancel();
        }
    }
}
impl Disk {
    pub fn new() -> Rc<Self> {
        let (p, top) = page(
            "Disk usage",
            "Choose a folder to see which immediate children consume the most space. This scanner never deletes or opens file contents.",
        );
        let controls = row(8);
        let choose = button("Choose folder", "primary");
        let stop = button("Cancel scan", "");
        stop.set_sensitive(false);
        controls.append(&choose);
        controls.append(&stop);
        top.append(&controls);
        let status = body("No folder selected.");
        status.set_max_width_chars(100);
        p.append(&status);
        let results = col(8);
        p.append(&results);
        let state = Rc::new(Self {
            page: wrapped(&p),
            results,
            status,
            choose,
            stop,
            job: Default::default(),
        });
        state.choose.connect_clicked(glib::clone!(
            #[weak]
            state,
            move |_| {
                let parent = state.page.root().and_downcast::<gtk::Window>();
                let dialog = gtk::FileDialog::builder()
                    .title("Choose a local folder to scan")
                    .build();
                let future = dialog.select_folder_future(parent.as_ref());
                glib::spawn_future_local(glib::clone!(
                    #[weak]
                    state,
                    async move {
                        match future.await {
                            Ok(file) => {
                                if let Some(path) = file.path() {
                                    state.scan(path);
                                } else {
                                    state.status.set_text("Choose a local folder.");
                                }
                            }
                            Err(e) if e.matches(gtk::DialogError::Dismissed) => (),
                            Err(e) => state.status.set_text(e.message()),
                        }
                    }
                ));
            }
        ));
        state.stop.connect_clicked(glib::clone!(
            #[weak]
            state,
            move |_| if let Some(cancel) = state.job.borrow().as_ref() {
                cancel.cancel();
                state.status.set_text("Cancelling scan…");
                state.stop.set_sensitive(false);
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
        while let Some(child) = self.results.first_child() {
            self.results.remove(&child);
        }
        self.choose.set_sensitive(false);
        self.stop.set_sensitive(true);
        self.status
            .set_text(&format!("Scanning {}…", clean(&path.to_string_lossy())));
        let cancel = CancellationToken::new();
        self.job.replace(Some(cancel.clone()));
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let result = gio::spawn_blocking(move || scan_usage(&path, &cancel)).await;
            if let Some(state) = weak.upgrade() {
                state.job.take();
                state.choose.set_sensitive(true);
                state.stop.set_sensitive(false);
                match result {
                    Ok(Ok(report)) => state.show(report),
                    Ok(Err(e)) => state.status.set_text(&e.to_string()),
                    Err(_) => state.status.set_text("Scan worker failed."),
                }
            }
        });
    }

    fn show(self: &Rc<Self>, report: UsageReport) {
        self.status.set_text(&format!(
            "{} — {} allocated; {} logical. {} entries examined; {} skipped. {}{}",
            clean(&report.root.to_string_lossy()),
            size(report.allocated),
            size(report.logical),
            report.entries,
            report.skipped,
            if report.limited {
                "Scan limit reached. Results are partial. "
            } else {
                ""
            },
            if report.hidden_rows > 0 {
                "Only the 100 largest entries are shown."
            } else {
                ""
            }
        ));
        let group = section("Largest entries by allocated size");
        group.append(&body("Links, nested mounts and inaccessible entries are skipped. Shared hard links count once; actual recoverable space may differ. Select a directory to drill down."));
        if let Some(parent) = report.root.parent() {
            let parent = parent.to_owned();
            let up = button("Scan parent folder", "quiet");
            up.connect_clicked(glib::clone!(
                #[weak(rename_to = state)]
                self,
                move |_| state.scan(parent.clone())
            ));
            group.append(&up);
        }
        for item in report.rows {
            let line_row = row(8);
            let name = clean(&item.name.to_string_lossy());
            let path = report.root.join(&item.name);
            let details = col(4);
            details.set_hexpand(true);
            details.append(&line(&name, ""));
            let bar = gtk::ProgressBar::new();
            bar.set_fraction(if report.allocated == 0 {
                0.
            } else {
                (item.allocated as f64 / report.allocated as f64).clamp(0., 1.)
            });
            details.append(&bar);
            line_row.append(&details);
            line_row.append(&label(
                &format!("{} / {}", size(item.allocated), size(item.logical)),
                "muted",
            ));
            if item.directory {
                let down = button("Open", "quiet");
                down.connect_clicked(glib::clone!(
                    #[weak(rename_to = state)]
                    self,
                    move |_| state.scan(path.clone())
                ));
                line_row.append(&down);
            }
            group.append(&line_row);
        }
        self.results.append(&group);
    }
}
fn clean(text: &str) -> String {
    text.replace(char::is_control, "�")
}
fn size(bytes: u64) -> String {
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64;
    for unit in ["KiB", "MiB", "GiB", "TiB", "PiB", "EiB"] {
        value /= 1024.;
        if value < 1024. || unit == "EiB" {
            return format!("{value:.1} {unit}");
        }
    }
    unreachable!()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sizes_use_binary_units() {
        assert_eq!(size(1023), "1023 B");
        assert_eq!(size(1024), "1.0 KiB");
        assert_eq!(size(1 << 30), "1.0 GiB");
        assert_eq!(clean("a\nb"), "a�b");
    }
}
