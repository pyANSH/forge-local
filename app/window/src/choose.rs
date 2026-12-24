//! The system's own dialogs for choosing a file. One runs beside the window, which goes on drawing while it is open.

use std::path::PathBuf;
use std::sync::Arc;

#[derive(Clone, PartialEq, Debug)]
pub enum Want {
    /// A place to save at, with this one suggested. The system asks before a file that is there is replaced.
    Save(PathBuf),
    /// A file to read, first looked for in this folder.
    Open(PathBuf),
}

/// Asks for a file and waits. The answer is its path, nothing when the person cancelled, or an error when this system has
/// no such dialog.
pub type Choose = Arc<dyn Fn(Want) -> Result<Option<String>, String> + Send + Sync>;

/// To be called from any thread but the window's own. macOS shows the dialog on that one, inside the loop it runs there;
/// Windows and Linux show it where it was asked for.
pub fn system(window: &eframe::CreationContext) -> Choose {
    let dialog = rfd::FileDialog::new();
    // It stays in front of Forge's window. On macOS it is in front of everything anyway.
    #[cfg(not(target_os = "macos"))]
    let dialog = dialog.set_parent(window);
    #[cfg(target_os = "macos")]
    let _ = window;
    #[cfg(target_os = "linux")]
    log::set_logger(&LAST_WORD).map(|_| log::set_max_level(log::LevelFilter::Warn)).ok();
    Arc::new(move |want| {
        #[cfg(target_os = "linux")]
        LAST_WORD.0.store(false, std::sync::atomic::Ordering::Relaxed);
        let found = show(dialog.clone(), want);
        #[cfg(target_os = "linux")]
        if found.is_none() && LAST_WORD.0.load(std::sync::atomic::Ordering::Relaxed) {
            return Err("This computer has no file dialog that Forge can open".into());
        }
        found.map(|path| path.into_os_string().into_string().map_err(|_| "Forge can't use a file name like this one".into())).transpose()
    })
}

fn show(dialog: rfd::FileDialog, want: Want) -> Option<PathBuf> {
    match want {
        Want::Save(path) => {
            let dialog = match path.parent().filter(|f| f.is_dir()) {
                Some(folder) => dialog.set_directory(folder),
                None => dialog,
            };
            dialog.set_title("Save as").set_file_name(path.file_name().unwrap_or_default().to_string_lossy()).save_file()
        }
        Want::Open(folder) => {
            let dialog = if folder.is_dir() { dialog.set_directory(folder) } else { dialog };
            // Every .env file is a hidden one, and the dialogs of Linux can't be told to show those.
            let title = if cfg!(target_os = "linux") { "Choose a file (Ctrl+H shows hidden ones)" } else { "Choose a file" };
            dialog.set_title(title).set_show_hidden_files(true).pick_file()
        }
    }
}

/// rfd answers "nothing" for "Cancel" and for a system without such a dialog alike. Only the second is in its log, as the
/// last word: before that come the ways it tried.
#[cfg(target_os = "linux")]
struct LastWord(std::sync::atomic::AtomicBool);
#[cfg(target_os = "linux")]
static LAST_WORD: LastWord = LastWord(std::sync::atomic::AtomicBool::new(false));
#[cfg(target_os = "linux")]
impl log::Log for LastWord {
    fn enabled(&self, about: &log::Metadata) -> bool {
        about.target().starts_with("rfd")
    }
    fn log(&self, said: &log::Record) {
        if self.enabled(said.metadata()) {
            self.0.store(said.level() == log::Level::Error, std::sync::atomic::Ordering::Relaxed);
        }
    }
    fn flush(&self) {}
}
