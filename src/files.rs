use crate::{common::*, latest::Latest};
use file_lab::{
    CancellationToken, DuplicateOptions, DuplicateReport, LiteralReplacement, NameCase, Numbering,
    RenamePlan, RenameReceipt, RenameRules,
};
use gtk::{gio, glib, prelude::*};
use std::{
    cell::RefCell,
    fmt::Write,
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
};

const MAX_FILES: usize = 500;
fn safe_component(name: &str) -> bool {
    name.trim() == name
        && !matches!(name, "" | "." | "..")
        && name.len() <= 255
        && !name.contains('/')
        && !name.chars().any(char::is_control)
}
fn name(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .replace(char::is_control, "�")
}
pub(crate) fn digest(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(64);
    for byte in bytes {
        let _ = write!(s, "{byte:02x}");
    }
    s
}
// Use the standard escaped checksum-file convention for names with newlines or backslashes.
fn checksums(report: &DuplicateReport) -> Option<String> {
    let mut lines = String::new();
    for f in &report.fingerprints {
        let path = f.path.to_str()?;
        let escaped = path
            .replace('\\', "\\\\")
            .replace('\n', "\\n")
            .replace('\r', "\\r");
        if path != escaped {
            lines.push('\\');
        }
        let _ = writeln!(lines, "{}  {escaped}", digest(&f.sha256));
    }
    Some(lines)
}
struct Fields {
    prefix: gtk::Entry,
    suffix: gtk::Entry,
    find: gtk::Entry,
    replacement: gtk::Entry,
    case: gtk::DropDown,
    number: gtk::CheckButton,
    first: gtk::SpinButton,
    preserve: gtk::CheckButton,
    regex: gtk::CheckButton,
}
impl Fields {
    fn rules(&self) -> RenameRules {
        RenameRules {
            prefix: self.prefix.text().to_string(),
            suffix: self.suffix.text().to_string(),
            case: match self.case.selected() {
                1 => NameCase::Lower,
                2 => NameCase::Upper,
                3 => NameCase::Slug,
                _ => NameCase::Keep,
            },
            numbering: self.number.is_active().then(|| Numbering {
                start: self.first.value_as_int() as u64,
                ..Default::default()
            }),
            preserve_extension: self.preserve.is_active(),
            regex: self.regex.is_active(),
            replacement: (!self.find.text().is_empty()).then(|| LiteralReplacement {
                find: self.find.text().to_string(),
                replace_with: self.replacement.text().to_string(),
            }),
        }
    }
}

pub struct Workshop {
    page: BoxUi,
    note: Notice,
    selected: RefCell<Vec<PathBuf>>,
    selector: BoxUi,
    fields: Fields,
    controls: BoxUi,
    tab: gtk::Stack,
    list: BoxUi,
    result: gtk::Label,
    count: gtk::Label,
    activity: gtk::Spinner,
    latest: Latest,
    ready: RefCell<Option<Arc<RenamePlan>>>,
    hashes: RefCell<Option<DuplicateReport>>,
    job: RefCell<Option<CancellationToken>>,
    destination: gtk::Entry,
    export: gtk::Button,
    in_place: gtk::Button,
    undo_rename: gtk::Button,
    receipts: RefCell<Vec<RenameReceipt>>,
    open: gtk::Button,
    previous: RefCell<Option<PathBuf>>,
    compare: gtk::Button,
    copy: gtk::Button,
    stop: gtk::Button,
}
impl Drop for Workshop {
    fn drop(&mut self) {
        if let Some(job) = self.job.take() {
            job.cancel();
        }
    }
}

impl Workshop {
    pub fn new(note: &Notice) -> Rc<Self> {
        let (page, head) = page(
            "File workshop",
            "Preview new names or compare file contents. Export copies, or explicitly rename originals with a recovery journal.",
        );
        let selector = row(5);
        let clear = button("Clear", "quiet");
        let add = action("Add files", "list-add", "primary");
        selector.append(&clear);
        selector.append(&add);
        head.append(&selector);
        let controls = col(14);
        let tab = gtk::Stack::new();
        tab.set_vhomogeneous(false);
        tab.set_hhomogeneous(false);
        let toggle = row(3);
        toggle.add_css_class("tabs");
        toggle.set_halign(gtk::Align::Start);
        let rename = gtk::ToggleButton::with_label("PowerRename");
        let duplicates = gtk::ToggleButton::with_label("Compare & hash");
        duplicates.set_group(Some(&rename));
        rename.set_active(true);
        toggle.append(&rename);
        toggle.append(&duplicates);
        let bar = row(12);
        bar.append(&toggle);
        let count = line("No files selected", "muted");
        bar.append(&count);
        controls.append(&bar);
        let form = section("");
        let a = row(9);
        a.set_homogeneous(true);
        let prefix = entry("Project-");
        let suffix = entry("-final");
        let find = entry("Screenshot");
        let replacement = entry("Capture");
        replacement.set_sensitive(false);
        for (k, v) in [
            ("Prefix", &prefix),
            ("Suffix", &suffix),
            ("Find", &find),
            ("Replace with", &replacement),
        ] {
            v.set_max_length(255);
            a.append(&field(k, v));
        }
        form.append(&a);
        let b = row(12);
        let case = choice(
            &["Keep case", "lowercase", "UPPERCASE", "words-with-dashes"],
            0,
        );
        case.update_property(&[gtk::accessible::Property::Label("Name case")]);
        let preserve = gtk::CheckButton::with_label("Keep extension");
        preserve.set_active(true);
        let number = gtk::CheckButton::with_label("Number from");
        let first = gtk::SpinButton::with_range(0., 9999., 1.);
        first.set_value(1.);
        first.set_sensitive(false);
        first.set_numeric(true);
        first.update_property(&[gtk::accessible::Property::Label("First number")]);
        let regex = gtk::CheckButton::with_label("Regular expression");
        regex.set_tooltip_text(Some("Use Rust regex syntax and $1 for captured groups."));
        b.append(&case);
        b.append(&regex);
        b.append(&preserve);
        b.append(&spacer());
        b.append(&number);
        b.append(&first);
        form.append(&b);
        let fields = Fields {
            prefix,
            suffix,
            find,
            replacement,
            case,
            number,
            first,
            preserve,
            regex,
        };
        tab.add_named(&form, Some("rename"));
        let analysis = section("Exact duplicates");
        let hint = body(
            "Compare file sizes and SHA-256 fingerprints, then check matching files byte for byte. Links to the same file can appear together.",
        );
        hint.set_max_width_chars(92);
        analysis.append(&hint);
        let actions = row(10);
        let compare = action("Compare files", "edit-find", "primary");
        let copy = action("Copy checksums", "edit-copy", "");
        actions.append(&compare);
        actions.append(&copy);
        analysis.append(&actions);
        tab.add_named(&analysis, Some("hash"));
        controls.append(&tab);
        page.append(&controls);
        let info = row(7);
        let result = line("", "caption");
        let activity = gtk::Spinner::new();
        let stop = button("Cancel", "");
        stop.set_visible(false);
        info.append(&activity);
        info.append(&result);
        info.append(&stop);
        page.append(&info);
        let list = col(5);
        list.add_css_class("inset");
        let view = scroll(&list);
        view.set_min_content_height(182);
        page.append(&view);
        let output = row(9);
        let destination = entry("New directory name");
        destination.set_text("Renamed copies");
        destination.set_max_length(255);
        let export = action("Choose parent folder…", "folder-new", "primary");
        export.set_sensitive(false);
        let open = button("Open copies", "");
        open.set_visible(false);
        output.append(&label("New folder", "caption"));
        output.append(&destination);
        output.append(&open);
        output.append(&export);
        page.append(&output);
        let original_actions = row(9);
        let in_place = button("Rename originals…", "");
        let undo_rename = button("Undo last rename…", "");
        original_actions.append(&spacer());
        original_actions.append(&in_place);
        original_actions.append(&undo_rename);
        page.append(&original_actions);
        let state = Rc::new(Self {
            page: wrapped(&page),
            note: note.clone(),
            selector,
            fields,
            controls,
            tab,
            list,
            result,
            count,
            activity,
            export,
            in_place,
            undo_rename,
            receipts: Default::default(),
            open,
            compare,
            copy,
            stop,
            destination,
            ready: Default::default(),
            hashes: Default::default(),
            selected: Default::default(),
            job: Default::default(),
            previous: Default::default(),
            latest: Default::default(),
        });
        rename.connect_toggled(glib::clone!(
            #[weak]
            state,
            #[weak]
            output,
            #[weak]
            original_actions,
            move |b| {
                let mode = if b.is_active() { "rename" } else { "hash" };
                output.set_visible(b.is_active());
                original_actions.set_visible(b.is_active());
                state.tab.set_visible_child_name(mode);
                state.refresh();
            }
        ));
        for widget in [
            &state.fields.prefix,
            &state.fields.suffix,
            &state.fields.find,
            &state.fields.replacement,
        ] {
            widget.connect_changed(glib::clone!(
                #[weak]
                state,
                move |_| {
                    state
                        .fields
                        .replacement
                        .set_sensitive(!state.fields.find.text().is_empty());
                    state.refresh();
                }
            ));
        }
        state.fields.case.connect_selected_notify(glib::clone!(
            #[weak]
            state,
            move |_| state.refresh()
        ));
        state.fields.regex.connect_toggled(glib::clone!(
            #[weak]
            state,
            move |_| state.refresh()
        ));
        state.fields.preserve.connect_toggled(glib::clone!(
            #[weak]
            state,
            move |_| state.refresh()
        ));
        state.fields.first.connect_value_changed(glib::clone!(
            #[weak]
            state,
            move |_| state.refresh()
        ));
        state.fields.number.connect_toggled(glib::clone!(
            #[weak]
            state,
            move |b| {
                state.fields.first.set_sensitive(b.is_active());
                state.refresh();
            }
        ));
        state.destination.connect_changed(glib::clone!(
            #[weak]
            state,
            move |_| state.buttons()
        ));
        drop_files(
            &page,
            glib::clone!(
                #[weak]
                state,
                move |paths| state.add(paths)
            ),
        );
        clear.connect_clicked(glib::clone!(
            #[weak]
            state,
            move |_| {
                state.selected.borrow_mut().clear();
                state.hashes.take();
                state.refresh();
            }
        ));
        add.connect_clicked(glib::clone!(
            #[weak]
            state,
            move |_| state.choose()
        ));
        state.export.connect_clicked(glib::clone!(
            #[weak]
            state,
            move |_| state.export()
        ));
        state.in_place.connect_clicked(glib::clone!(
            #[weak]
            state,
            move |_| state.confirm_originals()
        ));
        state.undo_rename.connect_clicked(glib::clone!(
            #[weak]
            state,
            move |_| state.confirm_undo()
        ));
        state.open.connect_clicked(glib::clone!(
            #[weak]
            state,
            move |_| if let Some(path) = state.previous.borrow().as_ref() {
                state.note.open(path);
            }
        ));
        state.compare.connect_clicked(glib::clone!(
            #[weak]
            state,
            move |_| state.compare()
        ));
        state.copy.connect_clicked(glib::clone!(
            #[weak]
            state,
            move |_| {
                if let Some(report) = state.hashes.borrow().as_ref() {
                    if let Some(data) = checksums(report) {
                        state.note.copy(&data);
                    } else {
                        state
                            .note
                            .show("A filename is not UTF-8. Copy individual hashes instead.");
                    }
                }
            }
        ));
        state.stop.connect_clicked(glib::clone!(
            #[weak]
            state,
            move |b| {
                if let Some(c) = state.job.borrow().as_ref() {
                    c.cancel();
                    b.set_sensitive(false);
                    state.message("Cancelling…", false);
                }
            }
        ));
        state.refresh();
        state
    }
    pub fn page(&self) -> BoxUi {
        self.page.clone()
    }
    fn buttons(&self) {
        let idle = self.job.borrow().is_none();
        let valid = safe_component(&self.destination.text());
        self.destination.set_tooltip_text(
            (!valid).then_some("Use one new folder name without slashes or surrounding spaces."),
        );
        toggle_style(&self.destination, "invalid", !valid);
        self.export
            .set_sensitive(idle && valid && self.ready.borrow().is_some());
        self.in_place
            .set_sensitive(idle && self.ready.borrow().is_some());
        self.undo_rename
            .set_sensitive(idle && !self.receipts.borrow().is_empty());
        self.compare
            .set_sensitive(idle && !self.selected.borrow().is_empty());
        self.copy
            .set_sensitive(idle && self.hashes.borrow().is_some());
        self.open.set_visible(self.previous.borrow().is_some());
        self.destination.set_sensitive(idle);
        self.controls.set_sensitive(idle);
        self.selector.set_sensitive(idle);
        self.list.set_sensitive(idle);
        self.stop.set_visible(!idle);
        self.stop.set_sensitive(!idle);
        self.activity.set_spinning(!idle);
    }
    fn message(&self, text: &str, error: bool) {
        self.result.set_text(text);
        self.result.set_tooltip_text(Some(text));
        toggle_style(&self.result, "warn", error);
    }
    pub fn add(self: &Rc<Self>, paths: Vec<PathBuf>) {
        if self.job.borrow().is_some() {
            self.note.show("Wait for the current file operation.");
            return;
        }
        let mut all = self.selected.borrow().clone();
        for path in paths {
            if !all.contains(&path) {
                all.push(path);
            }
            if all.len() > MAX_FILES {
                self.note.show("Select up to 500 files at a time.");
                return;
            }
        }
        self.selected.replace(all);
        self.hashes.take();
        self.refresh();
    }
    fn choose(self: &Rc<Self>) {
        let Some(parent) = self.page.root().and_downcast::<gtk::Window>() else {
            return;
        };
        choose_files(
            &parent,
            &self.note,
            glib::clone!(
                #[weak(rename_to=state)]
                self,
                move |paths| state.add(paths)
            ),
        );
    }
    fn refresh(self: &Rc<Self>) {
        self.latest.cancel();
        self.ready.take();
        let paths = self.selected.borrow().clone();
        let n = paths.len();
        self.count.set_text(&format!(
            "{n} file{} selected",
            if n == 1 { "" } else { "s" }
        ));
        self.buttons();
        self.draw(None);
        if n == 0 {
            self.message("Drop files here or choose Add files.", false);
            return;
        }
        if self.tab.visible_child_name().as_deref() == Some("hash") {
            self.report();
            return;
        }
        self.activity.start();
        self.message("Building preview…", false);
        let rules = self.fields.rules();
        self.latest.run(
            115,
            move || file_lab::preview_rename(&paths, &rules),
            glib::clone!(
                #[weak(rename_to=this)]
                self,
                move |res: Result<Result<RenamePlan, file_lab::FileLabError>, ()>| {
                    match res {
                        Ok(Ok(plan)) => {
                            this.draw(Some(&plan));
                            this.ready.replace(Some(Arc::new(plan)));
                            this.message("Preview    ·    Original name and output name", false);
                        }
                        Ok(Err(e)) => this.message(&e.to_string(), true),
                        Err(_) => this.message("Could not preview this selection.", true),
                    }
                    this.buttons();
                }
            ),
        );
    }
    fn draw(self: &Rc<Self>, plan: Option<&RenamePlan>) {
        clear(&self.list);
        let hashing = self.tab.visible_child_name().as_deref() == Some("hash");
        let files = self.selected.borrow();
        if files.is_empty() {
            let blank = col(10);
            blank.set_vexpand(true);
            blank.set_halign(gtk::Align::Center);
            blank.set_valign(gtk::Align::Center);
            let art = icon("folder", 45);
            art.add_css_class("icon");
            blank.append(&art);
            blank.append(&label("Add files to get started", "heading"));
            self.list.append(&blank);
        }
        let hashes = self.hashes.borrow();
        let mut group = vec![None; files.len()];
        if hashing && let Some(report) = hashes.as_ref() {
            for (g, members) in report.groups.iter().enumerate() {
                for i in members {
                    group[*i] = Some(g + 1);
                }
            }
        }
        for (i, path) in files.iter().enumerate() {
            if i > 0 {
                self.list.append(&divider());
            }
            let r = row(9);
            let original = line(&name(path), "");
            original.set_tooltip_text(Some(&path.to_string_lossy()));
            original.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
            r.append(&original);
            if let Some(pl) = plan {
                r.append(&icon("go-next", 16));
                let out = &pl.entries()[i].target_name;
                let target = line(out, "accent");
                target.set_tooltip_text(Some(out));
                target.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
                r.append(&target);
            }
            if hashing && let Some(report) = hashes.as_ref() {
                let f = &report.fingerprints[i];
                let hash = digest(&f.sha256);
                let tag = if let Some(g) = group[i] {
                    label(&format!("Match {g}"), "pill")
                } else {
                    label("Unique", "detail")
                };
                r.append(&tag);
                let checksum = line(&hash, "mono");
                checksum.set_tooltip_text(Some(&format!("{} bytes    ·    {hash}", f.bytes)));
                r.append(&checksum);
                r.append(&copy_button(&checksum, &self.note));
            }
            let remove = icon_button("window-close", "Remove from selection");
            r.append(&remove);
            remove.connect_clicked(glib::clone!(
                #[weak(rename_to=this)]
                self,
                move |_| {
                    this.selected.borrow_mut().remove(i);
                    this.hashes.take();
                    this.refresh();
                }
            ));
            self.list.append(&r);
        }
    }
    fn report(&self) {
        if let Some(h) = self.hashes.borrow().as_ref() {
            let groups = h.groups.len();
            let repeats: usize = h.groups.iter().map(|g| g.len() - 1).sum();
            self.message(
                &format!(
                    "{} checked    ·    {groups} matching groups    ·    {repeats} extra copies",
                    h.fingerprints.len()
                ),
                false,
            );
        } else {
            self.message("Compare the selected files to see their hashes.", false);
        }
    }
    fn start(&self, status: &str) -> CancellationToken {
        let token = CancellationToken::new();
        self.job.replace(Some(token.clone()));
        self.message(status, false);
        self.buttons();
        token
    }
    fn compare(self: &Rc<Self>) {
        let paths = self.selected.borrow().clone();
        self.hashes.take();
        self.draw(None);
        let token = self.start("Hashing files and comparing matches…");
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let result = gio::spawn_blocking(move || {
                file_lab::find_duplicates(&paths, DuplicateOptions { exact: true }, &token)
            })
            .await;
            if let Some(state) = weak.upgrade() {
                state.job.take();
                match result {
                    Ok(Ok(report)) => {
                        state.hashes.replace(Some(report));
                        state.draw(None);
                        state.report();
                    }
                    Ok(Err(e)) => state.message(&e.to_string(), true),
                    Err(_) => state.message("Comparison failed.", true),
                }
                state.buttons();
            }
        });
    }
    fn confirm_originals(self: &Rc<Self>) {
        let Some(plan) = self.ready.borrow().clone() else {
            return;
        };
        let alert = gtk::AlertDialog::builder()
            .message("Rename original files in place?")
            .detail("Only the previewed names will be changed, in one directory. Existing names are never overwritten. A private recovery journal is written first; the batch can stop partway if a file changes or an error occurs.")
            .buttons(["Cancel", "Rename originals"])
            .cancel_button(0).default_button(0).build();
        let owner = self.page.root().and_downcast::<gtk::Window>();
        alert.choose(owner.as_ref(), gio::Cancellable::NONE, glib::clone!(
            #[weak(rename_to=state)] self,
            move |answer| {
                if answer != Ok(1) { return; }
                if state.job.borrow().is_some() || state.ready.borrow().as_ref().is_none_or(|p| !Arc::ptr_eq(p,&plan)) {
                    state.note.show("Selection changed. Review the new preview.");
                    return;
                }
                let token = state.start("Renaming originals…");
                let weak = Rc::downgrade(&state);
                let journal_dir = config("rename-journals");
                let hold = gio::Application::default().map(|app| app.hold());
                glib::spawn_future_local(async move {
                    let result = gio::spawn_blocking(move || file_lab::rename_in_place(&plan,&journal_dir,&token)).await;
                    let _hold = hold;
                    if let Some(state) = weak.upgrade() {
                        state.job.take();
                        match result {
                            Ok(Ok(out)) => {
                                let count = out.receipt.count();
                                let journal = out.receipt.journal_path().display().to_string();
                                if count > 0 { state.receipts.borrow_mut().push(out.receipt); }
                                state.selected.borrow_mut().clear();
                                state.hashes.take();
                                state.refresh();
                                let status = format!("{count} verified renames. Journal: {journal}");
                                if let Some(issue) = out.issue { state.message(&format!("{status}. {issue}"),true); }
                                else { state.message(&status,false); }
                            }
                            Ok(Err(e)) => state.message(&e.to_string(),true),
                            Err(_) => state.message("Rename worker failed. Inspect the recovery journal before retrying.",true),
                        }
                        state.buttons();
                    }
                });
            }
        ));
    }
    fn confirm_undo(self: &Rc<Self>) {
        if self.receipts.borrow().is_empty() {
            return;
        }
        let alert = gtk::AlertDialog::builder()
            .message("Undo the last original-file rename?")
            .detail("Only verified moved files are restored. Changed files or occupied original names stop undo without overwriting anything.")
            .buttons(["Cancel","Undo rename"]).cancel_button(0).default_button(0).build();
        let owner = self.page.root().and_downcast::<gtk::Window>();
        alert.choose(
            owner.as_ref(),
            gio::Cancellable::NONE,
            glib::clone!(
                #[weak(rename_to=state)]
                self,
                move |answer| {
                    if answer != Ok(1) || state.job.borrow().is_some() {
                        return;
                    }
                    let Some(receipt) = state.receipts.borrow_mut().pop() else {
                        return;
                    };
                    let count = receipt.count();
                    let token = state.start("Undoing rename…");
                    let weak = Rc::downgrade(&state);
                    let hold = gio::Application::default().map(|app| app.hold());
                    glib::spawn_future_local(async move {
                        let result =
                            gio::spawn_blocking(move || file_lab::undo_rename(receipt, &token))
                                .await;
                        let _hold = hold;
                        if let Some(state) = weak.upgrade() {
                            state.job.take();
                            state.selected.borrow_mut().clear();
                            state.hashes.take();
                            state.refresh();
                            match result {
                                Ok(out) => {
                                    out.refresh_older(&mut state.receipts.borrow_mut());
                                    let left = out.receipt.count();
                                    let journal = out.receipt.journal_path().display().to_string();
                                    if left > 0 {
                                        state.receipts.borrow_mut().push(out.receipt);
                                    }
                                    let status = format!(
                                        "{} verified renames restored. Journal: {journal}",
                                        count - left
                                    );
                                    if let Some(issue) = out.issue {
                                        state.message(&format!("{status}. {issue}"), true);
                                    } else {
                                        state.message(&status, false);
                                    }
                                }
                                Err(_) => state.message(
                                    "Undo worker failed; inspect the recovery journal.",
                                    true,
                                ),
                            }
                            state.buttons();
                        }
                    });
                }
            ),
        );
    }
    fn export(self: &Rc<Self>) {
        let folder = self.destination.text().to_string();
        let Some(plan) = self.ready.borrow().clone() else {
            return;
        };
        if !safe_component(&folder) {
            return;
        }
        let weak = Rc::downgrade(self);
        let parent = self.page.root().and_downcast::<gtk::Window>();
        let dialog = gtk::FileDialog::builder()
            .title(format!("Choose a parent for {folder}"))
            .accept_label("Create copies here")
            .build();
        let request = dialog.select_folder_future(parent.as_ref());
        glib::spawn_future_local(async move {
            let answer = request.await;
            let Some(state) = weak.upgrade() else { return };
            let parent = match answer {
                Ok(f) => f.path(),
                Err(e) if e.matches(gtk::DialogError::Dismissed) => return,
                Err(e) => {
                    state.note.show(e.message());
                    return;
                }
            };
            let Some(parent) = parent else {
                state.note.show("Choose a local folder.");
                return;
            };
            if state
                .ready
                .borrow()
                .as_ref()
                .is_none_or(|p| !Arc::ptr_eq(p, &plan))
                || state.destination.text().as_str() != folder
                || state.job.borrow().is_some()
            {
                state
                    .note
                    .show("Selection changed. Check the new preview first.");
                return;
            }
            let path = parent.join(folder);
            let token = state.start("Writing copies to a new folder…");
            // Keep the GLib loop alive just long enough to drop a failed or cancelled staging directory.
            let _hold = gio::Application::default().map(|app| app.hold());
            drop(state);
            let result =
                gio::spawn_blocking(move || file_lab::export_copies(&plan, path, &token)).await;
            if let Some(state) = weak.upgrade() {
                state.job.take();
                match result {
                    Ok(Ok(r)) => {
                        state.message(
                            &format!("Copied {} files to {}", r.files, r.output_dir.display()),
                            false,
                        );
                        state.previous.replace(Some(r.output_dir));
                    }
                    Ok(Err(e)) => state.message(&e.to_string(), true),
                    Err(_) => state.message("Copy failed.", true),
                }
                state.buttons();
            }
        });
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn one_folder_only() {
        for path in [".", "..", "/", "../x", "x/y", "x\ny", " test", "test/", ""] {
            assert!(!safe_component(path));
        }
        assert!(safe_component("Review copies"));
    }
    #[test]
    fn standard_checksum_file_escapes_embedded_linebreaks() {
        let entry = file_lab::Fingerprint {
            sha256: [0x0a; 32],
            bytes: 0,
            path: "a\nb".into(),
        };
        let report = DuplicateReport {
            fingerprints: vec![entry],
            groups: vec![],
        };
        assert_eq!(
            checksums(&report).unwrap(),
            format!("\\{}  a\\nb\n", "0a".repeat(32))
        );
    }
}
