use crate::common::*;
use file_lab::{CancellationToken, CleanupCandidate, scan_cleanup};
use gtk::{gio, glib, prelude::*};
use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    rc::Rc,
};

#[derive(Debug, Default)]
struct TrashResult {
    moved: usize,
    issue: Option<String>,
}
// A batch is not atomic. Verify every selected candidate before starting, then
// each again immediately before calling the desktop Trash implementation.
fn trash_candidates(
    items: &[CleanupCandidate],
    cancel: &CancellationToken,
    mut trash: impl FnMut(&Path) -> Result<(), String>,
) -> TrashResult {
    let mut result = TrashResult::default();
    for item in items {
        if cancel.is_cancelled() {
            result.issue = Some("Cancelled before moving files.".into());
            return result;
        }
        if let Err(e) = item.verify() {
            result.issue = Some(e.to_string());
            return result;
        }
    }
    for item in items {
        if cancel.is_cancelled() {
            result.issue = Some("Cancelled.".into());
            break;
        }
        if let Err(e) = item
            .verify()
            .map_err(|e| e.to_string())
            .and_then(|_| trash(&item.path))
        {
            result.issue = Some(format!("Stopped at {}: {e}", item.path.display()));
            break;
        }
        result.moved += 1;
    }
    result
}
pub struct Cleanup {
    page: BoxUi,
    controls: BoxUi,
    min_size: gtk::SpinButton,
    min_age: gtk::SpinButton,
    status: gtk::Label,
    results: BoxUi,
    trash: gtk::Button,
    stop: gtk::Button,
    items: RefCell<Vec<(CleanupCandidate, gtk::CheckButton)>>,
    job: RefCell<Option<CancellationToken>>,
}
impl Drop for Cleanup {
    fn drop(&mut self) {
        if let Some(job) = self.job.take() {
            job.cancel();
        }
    }
}
impl Cleanup {
    pub fn new() -> Rc<Self> {
        let (p, _) = page(
            "Cleanup review",
            "Find large or older files in a chosen non-hidden home folder. Review each file before moving it to the desktop Trash. Nothing is permanently deleted.",
        );
        let controls = row(8);
        let min_size = gtk::SpinButton::with_range(0., 1_048_576., 1.);
        min_size.set_value(100.);
        let min_age = gtk::SpinButton::with_range(0., 36500., 1.);
        min_age.set_value(30.);
        controls.append(&field("Minimum size (MiB)", &min_size));
        controls.append(&field("Minimum age (days)", &min_age));
        let choose = button("Choose folder and scan", "primary");
        controls.append(&choose);
        p.append(&controls);
        let status = body(
            "No selection. Only immediate, non-hidden, single-link regular files are eligible. System folders, nested mounts and shared writable directories are excluded.",
        );
        status.set_max_width_chars(100);
        p.append(&status);
        let results = col(8);
        p.append(&results);
        let actions = row(8);
        let trash = button("Move checked files to Trash…", "");
        trash.set_sensitive(false);
        let stop = button("Cancel", "");
        stop.set_sensitive(false);
        actions.append(&trash);
        actions.append(&stop);
        p.append(&actions);
        let state = Rc::new(Self {
            page: wrapped(&p),
            controls,
            min_size,
            min_age,
            status,
            results,
            trash,
            stop,
            items: Default::default(),
            job: Default::default(),
        });
        choose.connect_clicked(glib::clone!(
            #[weak]
            state,
            move |_| {
                let parent = state.page.root().and_downcast::<gtk::Window>();
                let dialog = gtk::FileDialog::builder()
                    .title("Choose a home folder to review")
                    .build();
                glib::spawn_future_local(glib::clone!(
                    #[weak]
                    state,
                    async move {
                        match dialog.select_folder_future(parent.as_ref()).await {
                            Ok(folder) => {
                                if let Some(path) = folder.path() {
                                    state.scan(path);
                                } else {
                                    state.status.set_text("Choose a local home folder.");
                                }
                            }
                            Err(e) if e.matches(gtk::DialogError::Dismissed) => (),
                            Err(e) => state.status.set_text(e.message()),
                        }
                    }
                ));
            }
        ));
        for field in [&state.min_size, &state.min_age] {
            field.connect_value_changed(glib::clone!(
                #[weak]
                state,
                move |_| {
                    state.clear();
                    state
                        .status
                        .set_text("Filters changed. Choose a folder to rescan.");
                }
            ));
        }
        state.stop.connect_clicked(glib::clone!(
            #[weak]
            state,
            move |_| if let Some(job) = state.job.borrow().as_ref() {
                job.cancel();
                state.status.set_text("Cancelling…");
            }
        ));
        state.trash.connect_clicked(glib::clone!(
            #[weak]
            state,
            move |_| state.confirm_trash()
        ));
        state
    }
    pub fn page(&self) -> BoxUi {
        self.page.clone()
    }
    fn clear(&self) {
        self.items.borrow_mut().clear();
        while let Some(child) = self.results.first_child() {
            self.results.remove(&child);
        }
        self.trash.set_sensitive(false);
    }
    fn selected(&self) -> Vec<CleanupCandidate> {
        self.items
            .borrow()
            .iter()
            .filter(|(_, check)| check.is_active())
            .map(|(item, _)| item.clone())
            .collect()
    }
    fn busy(&self, busy: bool) {
        self.controls.set_sensitive(!busy);
        self.results.set_sensitive(!busy);
        self.stop.set_sensitive(busy);
        self.trash
            .set_sensitive(!busy && !self.selected().is_empty());
    }
    fn scan(self: &Rc<Self>, folder: PathBuf) {
        if self.job.borrow().is_some() {
            return;
        }
        self.clear();
        self.busy(true);
        self.status.set_text("Scanning selected folder…");
        let token = CancellationToken::new();
        self.job.replace(Some(token.clone()));
        let bytes = self.min_size.value_as_int() as u64 * 1024 * 1024;
        let days = self.min_age.value_as_int() as u64;
        let home = glib::home_dir();
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let result =
                gio::spawn_blocking(move || scan_cleanup(&home, &folder, bytes, days, &token))
                    .await;
            let Some(state) = weak.upgrade() else {
                return;
            };
            state.job.take();
            match result {
                Ok(Ok(report)) => {
                    state.status.set_text(&format!("{} candidates shown, {} examined, {} skipped. {} {} Check only files you intend to move. The Trash does not immediately free disk space.",report.candidates.len(),report.examined,report.skipped,if report.limited {"Scan limit reached; partial results."}else{""},if report.hidden>0{"Only the 100 largest matches are shown."}else{""}));
                    for item in report.candidates {
                        let line_row = row(8);
                        let check = gtk::CheckButton::new();
                        check.update_property(&[gtk::accessible::Property::Label(&format!(
                            "Select {}",
                            item.path.display()
                        ))]);
                        line_row.append(&check);
                        let text = item
                            .path
                            .file_name()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .replace(char::is_control, "�");
                        let name = line(&text, "");
                        name.set_tooltip_text(Some(&item.path.to_string_lossy()));
                        line_row.append(&name);
                        line_row.append(&label(
                            &format!(
                                "{:.1} MiB allocated · {:.1} MiB logical · {} days",
                                item.allocated as f64 / 1048576.,
                                item.logical as f64 / 1048576.,
                                item.age_days
                            ),
                            "muted",
                        ));
                        state.results.append(&line_row);
                        check.connect_toggled(glib::clone!(
                            #[weak]
                            state,
                            move |_| state.trash.set_sensitive(
                                state.job.borrow().is_none() && !state.selected().is_empty()
                            )
                        ));
                        state.items.borrow_mut().push((item, check));
                    }
                }
                Ok(Err(e)) => state.status.set_text(&e.to_string()),
                Err(_) => state.status.set_text("Scan worker failed."),
            }
            state.busy(false);
        });
    }
    fn confirm_trash(self: &Rc<Self>) {
        let items = self.selected();
        if items.is_empty() || self.job.borrow().is_some() {
            return;
        }
        let display = format!("Move {} checked files to Trash?", items.len());
        let alert=gtk::AlertDialog::builder().message(display).detail("The files must still match the preview. Recover them through the desktop Trash. If Trash is unavailable or a file changes, the operation stops; there is no permanent-delete fallback.").buttons(["Cancel","Move checked files"]).cancel_button(0).default_button(0).build();
        let owner = self.page.root().and_downcast::<gtk::Window>();
        alert.choose(owner.as_ref(),gio::Cancellable::NONE,glib::clone!(#[weak(rename_to=state)] self,move |answer|{
            if answer!=Ok(1)||state.job.borrow().is_some(){return;}
            if !state.selected().iter().map(|x|&x.path).eq(items.iter().map(|x|&x.path)){state.status.set_text("Selection changed. Review it again.");return;}
            state.busy(true); state.status.set_text("Moving explicitly checked files to Trash…");
            let token=CancellationToken::new();state.job.replace(Some(token.clone()));
            let weak=Rc::downgrade(&state);
            let hold=gio::Application::default().map(|app|app.hold());
            let selected=items.clone();
            glib::spawn_future_local(async move {
                let result=gio::spawn_blocking(move || trash_candidates(&selected,&token,|path|gio::File::for_path(path).trash(gio::Cancellable::NONE).map_err(|e|e.to_string()))).await;
                let _hold=hold;
                if let Some(state)=weak.upgrade(){
                    state.job.take();state.clear();state.busy(false);
                    match result{
                        Ok(report)=>state.status.set_text(&format!("{} files moved to Trash. {} Rescan to see current files.",report.moved,report.issue.unwrap_or_default())),
                        Err(_)=>state.status.set_text("Trash worker failed. Rescan and inspect Trash before retrying."),
                    }
                }
            });
        }));
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::PermissionsExt};
    #[test]
    fn desktop_trash_fixture_if_isolated_home_requested() {
        let Some(expected) = std::env::var_os("PT_ISOLATED_TRASH_HOME") else {
            return;
        };
        let home = PathBuf::from(expected);
        assert_eq!(home, glib::home_dir());
        // Explicit isolated HOME only; never use the user's real Trash in tests.
        assert!(home.join("isolated-test.marker").is_file());
        let folder = tempfile::Builder::new()
            .prefix("fixture-")
            .permissions(fs::Permissions::from_mode(0o700))
            .tempdir_in(&home)
            .unwrap();
        let path = folder.path().join("powertoys-trash-fixture.txt");
        fs::write(&path, b"synthetic cleanup fixture").unwrap();
        let report = scan_cleanup(&home, folder.path(), 0, 0, &CancellationToken::new()).unwrap();
        assert_eq!(report.candidates.len(), 1);
        let result = trash_candidates(&report.candidates, &CancellationToken::new(), |path| {
            gio::File::for_path(path)
                .trash(gio::Cancellable::NONE)
                .map_err(|e| e.to_string())
        });
        assert_eq!(result.moved, 1, "{:?}", result.issue);
        assert!(!path.exists());
        let trashed = glib::user_data_dir().join("Trash/files/powertoys-trash-fixture.txt");
        assert_eq!(fs::read(trashed).unwrap(), b"synthetic cleanup fixture");
    }
    #[test]
    fn changed_candidate_prevents_any_trash_and_failure_never_falls_back() {
        let home = tempfile::Builder::new()
            .permissions(fs::Permissions::from_mode(0o700))
            .tempdir()
            .unwrap();
        let a = home.path().join("a");
        let b = home.path().join("b");
        fs::write(&a, b"aaa").unwrap();
        fs::write(&b, b"bbb").unwrap();
        let r = scan_cleanup(home.path(), home.path(), 0, 0, &CancellationToken::new()).unwrap();
        fs::write(&b, b"changed").unwrap();
        let report = trash_candidates(&r.candidates, &CancellationToken::new(), |_| {
            panic!("changed selection must be rejected")
        });
        assert_eq!(report.moved, 0);
        assert!(report.issue.is_some());
        let r = scan_cleanup(home.path(), home.path(), 0, 0, &CancellationToken::new()).unwrap();
        let report = trash_candidates(&r.candidates, &CancellationToken::new(), |_| {
            Err("simulated Trash failure".into())
        });
        assert_eq!(report.moved, 0);
        assert!(report.issue.is_some());
        assert!(a.exists() && b.exists());
    }
}
