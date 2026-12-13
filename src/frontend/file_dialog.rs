//! Native dialogs return Ok(None) on cancellation. Only an error should
//! open the in-window picker, with the same title, folder and filename.
use eframe::egui;
use egui_file_dialog::{DialogState, FileDialog as Embedded};
use std::path::PathBuf;
use std::thread::JoinHandle;
use std::time::Duration;

#[derive(Clone, Copy)]
enum Mode {
    Open,
    Folder,
    Save,
}

#[derive(Default)]
pub(super) struct FileDialog {
    title: Option<String>,
    directory: Option<PathBuf>,
    filename: Option<String>,
    pending: Option<(Mode, JoinHandle<native_dialog::Result<Option<PathBuf>>>)>,
    fallback: Option<Embedded>,
    picked: Option<PathBuf>,
}

impl FileDialog {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn title(mut self, title: &str) -> Self {
        self.title = Some(title.into());
        self
    }

    pub fn initial_directory(mut self, directory: PathBuf) -> Self {
        self.directory = Some(directory);
        self
    }

    pub fn default_file_name(mut self, name: &str) -> Self {
        self.filename = Some(name.into());
        self
    }

    pub fn pick_file(&mut self) {
        self.open(Mode::Open);
    }

    pub fn pick_directory(&mut self) {
        self.open(Mode::Folder);
    }

    pub fn save_file(&mut self) {
        self.open(Mode::Save);
    }

    fn open(&mut self, mode: Mode) {
        let mut builder = native_dialog::DialogBuilder::file();
        if let Some(title) = &self.title {
            builder = builder.set_title(title);
        }
        if let Some(dir) = &self.directory {
            builder = builder.set_location(dir);
        }
        if let Some(name) = &self.filename {
            builder = builder.set_filename(name);
        }
        // On macOS show() changes the whole application's activation policy
        // to Accessory. spawn() uses AppKit's completion handler instead.
        // Only the worker waits for the user, never the event loop.
        #[cfg(target_os = "macos")]
        let choose = move || {
            use futures_lite::future::block_on;
            match mode {
                Mode::Open => block_on(builder.open_single_file().spawn()),
                Mode::Folder => block_on(builder.open_single_dir().spawn()),
                Mode::Save => block_on(builder.save_single_file().spawn()),
            }
        };
        #[cfg(not(target_os = "macos"))]
        let choose = move || match mode {
            Mode::Open => builder.open_single_file().show(),
            Mode::Folder => builder.open_single_dir().show(),
            Mode::Save => builder.save_single_file().show(),
        };
        match std::thread::Builder::new().spawn(choose) {
            Ok(handle) => self.pending = Some((mode, handle)),
            Err(_) => self.open_embedded(mode),
        }
    }

    fn open_embedded(&mut self, mode: Mode) {
        let mut dialog = Embedded::new();
        if let Some(title) = &self.title {
            dialog = dialog.title(title);
        }
        if let Some(dir) = &self.directory {
            dialog = dialog.initial_directory(dir.clone());
        }
        if let Some(name) = &self.filename {
            dialog = dialog.default_file_name(name);
        }
        match mode {
            Mode::Open => dialog.pick_file(),
            Mode::Folder => dialog.pick_directory(),
            Mode::Save => dialog.save_file(),
        }
        self.fallback = Some(dialog);
    }

    pub fn is_open(&self) -> bool {
        self.pending.is_some() || self.fallback.is_some()
    }

    pub fn update(&mut self, ctx: &egui::Context) {
        if let Some((mode, handle)) = self.pending.take() {
            if !handle.is_finished() {
                self.pending = Some((mode, handle));
                ctx.request_repaint_after(Duration::from_millis(50));
                return;
            }
            match handle.join() {
                Ok(Ok(path)) => self.picked = path,
                _ => self.open_embedded(mode),
            }
        }
        if let Some(dialog) = &mut self.fallback {
            dialog.update(ctx);
            if *dialog.state() != DialogState::Open {
                self.picked = dialog.take_picked();
                self.fallback = None;
            }
        }
    }

    pub fn take_picked(&mut self) -> Option<PathBuf> {
        self.picked.take()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unavailable_native_backend_opens_embedded_picker() {
        for mode in [Mode::Open, Mode::Folder, Mode::Save] {
            let mut dialog = FileDialog::new();
            dialog.pending = Some((mode, std::thread::spawn(|| Err(native_dialog::Error::MissingDep))));
            let ctx = egui::Context::default();
            while dialog.pending.is_some() {
                ctx.run_ui(Default::default(), |ui| dialog.update(ui.ctx())).textures_delta.clear();
            }
            assert!(dialog.fallback.is_some());
        }
    }

    #[test]
    fn cancellation_and_selection_do_not_open_another_picker() {
        let ctx = egui::Context::default();
        for selected in [None, Some(PathBuf::from("disk.rd"))] {
            let result = selected.clone();
            let mut dialog = FileDialog::new();
            dialog.pending = Some((Mode::Save, std::thread::spawn(move || Ok(result))));
            while dialog.pending.is_some() {
                dialog.update(&ctx);
                std::thread::yield_now();
            }
            assert!(!dialog.is_open());
            assert_eq!(dialog.take_picked(), selected);
            assert!(dialog.take_picked().is_none());
        }
    }
}
