//! The command `forge` in a terminal. It is installed beside the window, where a terminal looks on Windows and with a .deb,
//! but not on macOS or in an AppImage. A person can have it added to the PATH in the settings, and taken off again. A
//! `forge` of another program is never touched.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// What the settings say about it.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct Said {
    /// `forge` in a new terminal is this Forge.
    pub works: bool,
    pub title: String,
    pub about: String,
    #[serde(default)]
    pub can: Option<Can>,
}
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Can {
    Add,
    Remove,
}

/// What is where Forge puts its command.
#[derive(PartialEq, Debug)]
#[cfg_attr(windows, allow(dead_code))]
enum There {
    Nothing,
    /// Forge's own, and where it leads.
    Ours(PathBuf),
    /// Another program's, in words.
    Other(String),
}

/// The command as it is now.
pub fn look() -> Said {
    match system::here() {
        Ok(here) => say(first(&system::folders()).as_deref(), &here.own, &here.place, &here.there(), here.adds()),
        Err(why) => Said { works: false, title: "\"forge\" doesn't work in a terminal".into(), about: why, can: None },
    }
}

/// Adds or removes it, as a person asked.
pub fn set(on: bool) -> Result<(), String> {
    let here = system::here()?;
    if on { here.adds().and_then(|_| here.add()) } else { here.remove() }
}

/// After an update the command is that of the new Forge.
#[cfg(target_os = "linux")]
pub fn refresh() -> Result<(), String> {
    system::here()?.refresh()
}

/// `first`: the `forge` a new terminal finds. `own`: the one of this Forge. `place`: where Forge puts it. `adds`: what adding
/// does, or why it can't be done.
fn say(first: Option<&Path>, own: &Path, place: &Path, there: &There, adds: Result<String, String>) -> Said {
    let ours = matches!(there, There::Ours(_));
    let works = first.is_some_and(|f| same(f, own) || (ours && same(f, place)));
    let at = place.display();
    let (title, about, can) = match (first, there) {
        (Some(_), There::Ours(to)) if works => ("\"forge\" works in a terminal", if to == place { at.to_string() } else { format!("{at}  →  {}", to.display()) }, Some(Can::Remove)),
        (Some(f), _) if works => ("\"forge\" works in a terminal", format!("{} {}", f.display(), if f == own { "came with Forge, so there is nothing to add." } else { "leads to this Forge already." }), None),
        (Some(f), There::Ours(_)) => ("Another \"forge\" comes first in a terminal", format!("{}. The one of this Forge is {at}.", described(f)), Some(Can::Remove)),
        (Some(f), _) => ("\"forge\" in a terminal is another program", format!("{}. Forge leaves it alone.", described(f)), None),
        (None, There::Ours(to)) if !place.exists() => ("\"forge\" in a terminal leads nowhere", format!("{at} leads to {}, which is gone.", to.display()), Some(Can::Add)),
        (None, There::Ours(_)) => {
            let folder = place.parent().unwrap_or(place).display();
            ("\"forge\" isn't found in a terminal yet", format!("{at} is there, but {folder} isn't on your PATH. Log in again, or add it in your shell's settings."), Some(Can::Remove))
        }
        (None, There::Other(what)) => ("\"forge\" doesn't work in a terminal", format!("{what}. Forge leaves it alone."), None),
        (None, There::Nothing) => ("\"forge\" doesn't work in a terminal yet", adds.clone().unwrap_or_else(|why| why), adds.is_ok().then_some(Can::Add)),
    };
    Said { works, title: title.into(), about, can }
}

fn same(a: &Path, b: &Path) -> bool {
    matches!((a.canonicalize(), b.canonicalize()), (Ok(a), Ok(b)) if a == b)
}

/// `/usr/local/bin/forge is a link to /opt/foundry/forge`, or only the path.
fn described(path: &Path) -> String {
    match std::fs::read_link(path) {
        Ok(to) => format!("{} is a link to {}", path.display(), to.display()),
        Err(_) => path.display().to_string(),
    }
}

/// The first `forge` in these folders, as a terminal looks for it.
fn first(folders: &[PathBuf]) -> Option<PathBuf> {
    let names: &[&str] = if cfg!(windows) { &["forge.com", "forge.exe", "forge.bat", "forge.cmd"] } else { &["forge"] };
    folders.iter().filter(|f| f.is_absolute()).flat_map(|f| names.iter().map(move |n| f.join(n))).find(|p| {
        #[cfg(unix)]
        let runs = |m: &std::fs::Metadata| std::os::unix::fs::PermissionsExt::mode(&m.permissions()) & 0o111 != 0;
        #[cfg(windows)]
        let runs = |_: &std::fs::Metadata| true;
        p.metadata().is_ok_and(|m| m.is_file() && runs(&m))
    })
}

/// The command beside the window's program.
fn own() -> Result<PathBuf, String> {
    let own = forge::keep::program().map_err(|e| format!("{e:#}"))?;
    if own.file_stem().is_some_and(|n| n == "forge") { Ok(own) } else { Err("The command \"forge\" isn't beside Forge's window, where it is installed".into()) }
}

/// macOS and Linux: a link in a folder on the PATH.
#[cfg(unix)]
mod system {
    use super::*;
    use std::process::{Command, Stdio};
    use std::time::Duration;

    pub struct Here {
        pub own: PathBuf,
        pub place: PathBuf,
        /// For an AppImage: what is in it is gone when it ends, so the link leads to a copy.
        pub copy: Option<PathBuf>,
        /// Where such a copy is, or was.
        pub kept: PathBuf,
    }

    pub fn here() -> Result<Here, String> {
        let own = own()?;
        let place = if cfg!(target_os = "macos") { "/usr/local/bin/forge".into() } else { std::env::home_dir().ok_or("this user has no home folder")?.join(".local/bin/forge") };
        let kept = forge::model::data_dir().map_err(|e| format!("{e:#}"))?.join("bin/forge");
        // Other programs in an AppImage hand their own on to what they start.
        let copy = image().filter(|i| own.starts_with(i)).map(|_| kept.clone());
        Ok(Here { own, place, copy, kept })
    }

    /// The folder an AppImage is open at while it runs.
    fn image() -> Option<PathBuf> {
        std::env::var_os("APPIMAGE").and(std::env::var_os("APPDIR")).filter(|d| !d.is_empty()).map(PathBuf::from)
    }

    impl Here {
        fn leads_to(&self) -> &Path {
            self.copy.as_deref().unwrap_or(&self.own)
        }

        pub fn there(&self) -> There {
            match std::fs::read_link(&self.place) {
                Ok(to) if self.is_ours(&to) => There::Ours(to),
                _ if std::fs::symlink_metadata(&self.place).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound) => There::Nothing,
                Ok(_) => There::Other(described(&self.place)),
                Err(_) => There::Other(format!("{} is another program", self.place.display())),
            }
        }

        /// Whether Forge made this link: it leads to this Forge, to its copy, or to a Forge that was somewhere else.
        fn is_ours(&self, to: &Path) -> bool {
            to == self.own || to == self.kept || to.ends_with("Forge.app/Contents/MacOS/forge") || (to.file_name().is_some_and(|n| n == "forge") && to.with_file_name("forge-app").exists())
        }

        pub fn adds(&self) -> Result<String, String> {
            if !cfg!(target_os = "macos") {
                return Ok(format!("Adds {}, for you only.", self.place.display()));
            }
            // The disk image it came on, or the place macOS runs a program from that was never moved.
            if self.own.starts_with("/Volumes") || self.own.components().any(|c| c.as_os_str() == "AppTranslocation") {
                return Err("Move Forge to the Applications folder first, and open it from there.".into());
            }
            Ok(format!("Adds a link in {}. macOS may ask for an administrator's password, which Forge never sees.", self.place.parent().unwrap_or(&self.place).display()))
        }

        pub fn add(&self) -> Result<(), String> {
            let there = self.there();
            if let There::Other(what) = &there {
                return Err(format!("{what}. Forge leaves it alone."));
            }
            if let Some(copy) = &self.copy {
                renew(&self.own, copy).map_err(|e| format!("{}: {e}", copy.display()))?;
            }
            self.change(&there, Some(self.leads_to()))
        }

        pub fn remove(&self) -> Result<(), String> {
            match self.there() {
                There::Nothing => {}
                There::Other(what) => return Err(format!("{what}. Forge leaves it alone.")),
                there => self.change(&there, None)?,
            }
            std::fs::remove_file(&self.kept).ok();
            Ok(())
        }

        /// Takes Forge's link away, if there is one, and puts one to `to` there.
        fn change(&self, there: &There, to: Option<&Path>) -> Result<(), String> {
            let direct = || -> std::io::Result<()> {
                if let There::Ours(_) = there {
                    std::fs::remove_file(&self.place)?;
                }
                if let Some(to) = to {
                    std::fs::create_dir_all(self.place.parent().unwrap_or(&self.place))?;
                    // Fails when something came there in between.
                    std::os::unix::fs::symlink(to, &self.place)?;
                }
                Ok(())
            };
            match direct() {
                #[cfg(target_os = "macos")]
                Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => as_administrator(&script(&self.place, there, to)),
                end => end.map_err(|e| format!("{}: {e}", self.place.display())),
            }
        }

        /// The copy of an older AppImage is made new, and a link to where Forge was leads to where it is.
        #[cfg(target_os = "linux")]
        pub fn refresh(&self) -> Result<(), String> {
            let There::Ours(to) = self.there() else { return Ok(()) };
            if let Some(copy) = &self.copy {
                renew(&self.own, copy).map_err(|e| format!("{}: {e}", copy.display()))?;
            }
            if to == self.leads_to() { Ok(()) } else { self.add() }
        }
    }

    /// Makes `to` a copy of `from`, if it isn't already. What runs from the old one goes on.
    fn renew(from: &Path, to: &Path) -> std::io::Result<()> {
        let now = std::fs::read(from)?;
        if std::fs::read(to).is_ok_and(|old| old == now) {
            return Ok(());
        }
        std::fs::create_dir_all(to.parent().unwrap_or(to))?;
        let new = to.with_extension(format!("new{}", std::process::id()));
        std::fs::copy(from, &new)?;
        std::fs::rename(&new, to)
    }

    /// What the administrator's shell runs. It looks again itself, so nothing that came there in between is overwritten.
    #[cfg(any(target_os = "macos", test))]
    fn script(place: &Path, there: &There, to: Option<&Path>) -> String {
        let quoted = |p: &Path| format!("'{}'", p.display().to_string().replace('\'', r"'\''"));
        let mut script = format!("p={}", quoted(place));
        if let There::Ours(old) = there {
            script += &format!("; if [ \"$(readlink \"$p\")\" = {} ]; then rm \"$p\" || exit 1; fi", quoted(old));
        }
        script += "; if [ -e \"$p\" ] || [ -L \"$p\" ]; then echo \"another program is at $p now\" >&2; exit 1; fi";
        if let Some(to) = to {
            script += &format!("; mkdir -p {} && ln -s {} \"$p\"", quoted(place.parent().unwrap_or(place)), quoted(to));
        }
        script
    }

    /// macOS asks for the password itself.
    #[cfg(target_os = "macos")]
    fn as_administrator(script: &str) -> Result<(), String> {
        const RUN: &str = "do shell script (item 1 of argv) with prompt \"Forge wants to change the command \\\"forge\\\" in /usr/local/bin.\" with administrator privileges";
        let out = Command::new("/usr/bin/osascript").args(["-e", "on run argv", "-e", RUN, "-e", "end run", script]).output().map_err(|e| e.to_string())?;
        let said = String::from_utf8_lossy(&out.stderr);
        match out.status.success() {
            true => Ok(()),
            // "User canceled."
            false if said.contains("-128") => Err("Nothing was changed: macOS got no password".into()),
            false => Err(said.trim().to_string()),
        }
    }

    /// The folders a new terminal looks in. A program that a desktop started doesn't have them, so the person's own shell says.
    pub fn folders() -> Vec<PathBuf> {
        let shell = std::env::var_os("SHELL").filter(|s| !s.is_empty()).unwrap_or("/bin/sh".into());
        let path = ask_shell(Path::new(&shell), Duration::from_secs(5)).map(Into::into).or(std::env::var_os("PATH")).unwrap_or_default();
        // What the AppImage itself put there is in no terminal.
        let image = image();
        std::env::split_paths(&path).filter(|p| !image.as_ref().is_some_and(|i| p.starts_with(i))).collect()
    }

    /// The PATH of this shell as a terminal starts it.
    fn ask_shell(shell: &Path, longest: Duration) -> Option<String> {
        unsafe extern "C" {
            fn setsid() -> i32;
        }
        let mut ask = Command::new(shell);
        ask.args(["-ilc", "env"]).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
        // Without a terminal of its own, a shell would reach for the one Forge was started from.
        // SAFETY: setsid is allowed between fork and exec, and touches no memory.
        unsafe { std::os::unix::process::CommandExt::pre_exec(&mut ask, || { setsid(); Ok(()) }) };
        let mut shell = ask.spawn().ok()?;
        let mut out = shell.stdout.take()?;
        let (tell, hear) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut said = vec![];
            std::io::Read::read_to_end(&mut out, &mut said).ok();
            tell.send(said).ok();
        });
        // Someone's settings can ask a question, or never end.
        let said = hear.recv_timeout(longest);
        if said.is_err() {
            shell.kill().ok();
        }
        shell.wait().ok();
        String::from_utf8_lossy(&said.ok()?).lines().rev().find_map(|l| l.strip_prefix("PATH=")).map(String::from)
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        /// A Forge in a folder of its own, with a home.
        fn forge(name: &str) -> (PathBuf, Here) {
            let root = std::env::temp_dir().join(format!("forge-command-{name}-{}", std::process::id()));
            std::fs::remove_dir_all(&root).ok();
            std::fs::create_dir_all(root.join("opt")).unwrap();
            let root = root.canonicalize().unwrap();
            for program in ["forge", "forge-app"] {
                program_at(&root.join("opt").join(program), "one");
            }
            let here = Here { own: root.join("opt/forge"), place: root.join("home/it's/bin/forge"), copy: None, kept: root.join("data/bin/forge") };
            (root, here)
        }
        fn program_at(path: &Path, says: &str) {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, format!("#!/bin/sh\necho {says}\n")).unwrap();
            std::fs::set_permissions(path, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        }
        fn runs(path: &Path) -> String {
            let out = loop {
                match Command::new(path).output() {
                    // Another test starts a program at this moment, and that one holds the new file open for as long.
                    Err(e) if e.kind() == std::io::ErrorKind::ExecutableFileBusy => std::thread::sleep(std::time::Duration::from_millis(10)),
                    said => break said.unwrap(),
                }
            };
            String::from_utf8(out.stdout).unwrap().trim().into()
        }

        #[test]
        fn a_link_comes_and_goes() {
            let (root, here) = forge("link");
            assert_eq!(here.there(), There::Nothing);
            here.add().unwrap();
            assert_eq!((here.there(), runs(&here.place)), (There::Ours(here.own.clone()), "one".into()));
            // Twice is fine, and so is a link to where Forge was before.
            here.add().unwrap();
            let before = root.join("old/forge");
            program_at(&before, "old");
            program_at(&before.with_file_name("forge-app"), "old");
            std::fs::remove_file(&here.place).unwrap();
            std::os::unix::fs::symlink(&before, &here.place).unwrap();
            assert_eq!(here.there(), There::Ours(before));
            here.add().unwrap();
            assert_eq!(runs(&here.place), "one");
            here.remove().unwrap();
            here.remove().unwrap();
            assert!(here.there() == There::Nothing && here.own.exists());
            std::fs::remove_dir_all(root).unwrap();
        }

        #[test]
        fn the_forge_of_another_program_stays() {
            let (root, here) = forge("other");
            program_at(&here.place, "foundry");
            for end in [here.add(), here.remove()] {
                assert!(end.unwrap_err().ends_with("is another program. Forge leaves it alone."));
            }
            assert_eq!(runs(&here.place), "foundry");
            // A link to it, or to something that isn't there now.
            for to in [root.join("foundry/forge"), root.join("gone/forge")] {
                std::fs::remove_file(&here.place).unwrap();
                std::os::unix::fs::symlink(&to, &here.place).unwrap();
                assert!(here.add().unwrap_err().contains(&format!("is a link to {}", to.display())) && here.remove().is_err());
                assert_eq!(std::fs::read_link(&here.place).unwrap(), to);
            }
            std::fs::remove_dir_all(root).unwrap();
        }

        #[cfg(target_os = "linux")]
        #[test]
        fn the_copy_from_an_appimage_follows_an_update() {
            let (root, mut here) = forge("image");
            here.copy = Some(here.kept.clone());
            here.refresh().unwrap();
            assert!(here.there() == There::Nothing && !here.kept.exists(), "only a person adds it");
            here.add().unwrap();
            assert_eq!(here.there(), There::Ours(here.kept.clone()));
            program_at(&here.own, "two");
            assert_eq!(runs(&here.place), "one", "it doesn't need the AppImage");
            here.refresh().unwrap();
            assert_eq!(runs(&here.place), "two");
            assert_eq!(std::fs::read_dir(root.join("data/bin")).unwrap().count(), 1);
            // Installed as a package later: the copy would only grow old.
            here.copy = None;
            here.refresh().unwrap();
            assert_eq!(here.there(), There::Ours(here.own.clone()));
            here.remove().unwrap();
            assert!(!here.kept.exists());
            std::fs::remove_dir_all(root).unwrap();
        }

        #[test]
        fn the_administrator_overwrites_nothing_either() {
            let (root, here) = forge("admin");
            let run = |there: &There, to: Option<&Path>| Command::new("sh").args(["-c", &script(&here.place, there, to)]).output().unwrap();
            assert!(run(&There::Nothing, Some(&here.own)).status.success());
            assert_eq!(here.there(), There::Ours(here.own.clone()));
            assert!(run(&here.there(), Some(&here.own)).status.success());
            assert!(run(&here.there(), None).status.success());
            assert_eq!(here.there(), There::Nothing);
            // Something came there since Forge looked.
            program_at(&here.place, "foundry");
            for (there, to) in [(There::Nothing, Some(&*here.own)), (There::Ours(here.own.clone()), Some(&*here.own)), (There::Ours(here.own.clone()), None)] {
                let end = run(&there, to);
                assert!(!end.status.success() && String::from_utf8_lossy(&end.stderr).contains("another program is at"));
                assert_eq!(runs(&here.place), "foundry");
            }
            std::fs::remove_dir_all(root).unwrap();
        }

        #[test]
        fn a_shell_says_where_it_looks() {
            let (root, _) = forge("shell");
            let shell = root.join("shell");
            std::fs::write(&shell, "#!/bin/sh\necho Welcome\n[ \"$1 $2\" = \"-ilc env\" ] && echo PATH=/a:/b\necho HOME=/x\n").unwrap();
            std::fs::set_permissions(&shell, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
            // Only once it can be started, see there.
            runs(&shell);
            assert_eq!(ask_shell(&shell, Duration::from_secs(5)).as_deref(), Some("/a:/b"));
            std::fs::write(&shell, "#!/bin/sh\nsleep 30\n").unwrap();
            let begun = std::time::Instant::now();
            assert_eq!(ask_shell(&shell, Duration::from_millis(200)), None);
            assert!(begun.elapsed() < Duration::from_secs(5));
            assert_eq!(ask_shell(&root.join("none"), Duration::from_secs(1)), None);
            std::fs::remove_dir_all(root).unwrap();
        }
    }
}

/// Windows: Forge's folder in the PATH of this user, the way the installer puts it there (app/windows/extra.nsh).
#[cfg(windows)]
mod system {
    use super::*;
    use windows_registry::{CURRENT_USER, Key, LOCAL_MACHINE};

    /// The installer reads this: `off` keeps an update from putting the folder back.
    const CHOICE: (&str, &str) = (r"Software\Forge", "Path");

    pub struct Here {
        pub own: PathBuf,
        pub place: PathBuf,
        /// What this user's settings are under.
        user: &'static Key,
    }

    pub fn here() -> Result<Here, String> {
        let own = own()?;
        Ok(Here { place: own.clone(), own, user: CURRENT_USER })
    }

    /// The raw text, so `%USERPROFILE%\bin` stays as it is. Only a PATH that isn't there is empty: one that can't be read is
    /// an error, or it would be written over.
    fn raw(key: &Key) -> Result<String, String> {
        const MISSING: i32 = 0x8007_0002_u32 as i32;
        match key.get_string("Path") {
            Err(e) if e.code().0 == MISSING => Ok(String::new()),
            path => path.map_err(|e| format!("The PATH can't be read: {e}")),
        }
    }

    fn said(e: impl std::fmt::Display) -> String {
        e.to_string()
    }

    impl Here {
        fn folder(&self) -> String {
            self.own.parent().unwrap_or(&self.own).display().to_string()
        }

        pub fn there(&self) -> There {
            let path = self.user.open("Environment").map_err(said).and_then(|k| raw(&k)).unwrap_or_default();
            if path.split(';').any(|p| same_folder(p, &self.folder())) { There::Ours(self.own.clone()) } else { There::Nothing }
        }

        pub fn adds(&self) -> Result<String, String> {
            Ok(format!("Adds {} to your PATH.", self.folder()))
        }

        pub fn add(&self) -> Result<(), String> {
            self.change(true)
        }

        pub fn remove(&self) -> Result<(), String> {
            self.change(false)
        }

        fn change(&self, on: bool) -> Result<(), String> {
            let choice = self.user.create(CHOICE.0).map_err(said)?;
            if on { choice.remove_value(CHOICE.1).ok(); } else { choice.set_string(CHOICE.1, "off").map_err(said)? }
            let key = self.user.create("Environment").map_err(said)?;
            key.set_expand_string("Path", with_folder(&raw(&key)?, &self.folder(), on)).map_err(said)?;
            tell_everyone();
            Ok(())
        }
    }

    /// New terminals get what the registry says, not what this program was started with: first the computer's, then the user's.
    pub fn folders() -> Vec<PathBuf> {
        let keys = [LOCAL_MACHINE.open(r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment"), CURRENT_USER.open("Environment")];
        let raw = keys.into_iter().flatten().filter_map(|k| raw(&k).ok()).collect::<Vec<_>>().join(";");
        std::env::split_paths(&expanded(&raw, |name| std::env::var(name).ok())).collect()
    }

    /// Programs that are open, such as the desktop, read the PATH again.
    fn tell_everyone() {
        #[link(name = "user32")]
        unsafe extern "system" {
            fn SendMessageTimeoutW(window: isize, message: u32, w: usize, l: *const u16, flags: u32, wait: u32, result: *mut usize) -> isize;
        }
        const EVERYONE: isize = 0xffff;
        const SETTINGS_CHANGED: u32 = 0x1a;
        const NOT_THE_HUNG: u32 = 2;
        let what: Vec<u16> = "Environment".encode_utf16().chain([0]).collect();
        // SAFETY: the text ends in a zero and lives until the call returns, and nothing is written without a result.
        unsafe { SendMessageTimeoutW(EVERYONE, SETTINGS_CHANGED, 0, what.as_ptr(), NOT_THE_HUNG, 3000, std::ptr::null_mut()) };
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn the_folder_comes_and_goes_and_the_installer_knows() {
            // A key of its own, away from the real settings.
            let name = format!(r"Software\ForgeTest-{}", std::process::id());
            let user: &'static Key = Box::leak(Box::new(CURRENT_USER.create(&name).unwrap()));
            let here = Here { own: r"C:\ForgeTest\forge.exe".into(), place: r"C:\ForgeTest\forge.exe".into(), user };
            assert_eq!(here.there(), There::Nothing);
            here.add().unwrap();
            let environment = user.open("Environment").unwrap();
            assert_eq!((raw(&environment).unwrap().as_str(), here.there()), (r"C:\ForgeTest", There::Ours(here.own.clone())));
            user.create("Environment").unwrap().set_expand_string("Path", r"%USERPROFILE%\bin;C:\ForgeTest;C:\Go").unwrap();
            let choice = || user.open(CHOICE.0).and_then(|k| k.get_string(CHOICE.1)).ok();
            assert_eq!(choice(), None);
            here.remove().unwrap();
            assert_eq!((raw(&environment).unwrap().as_str(), here.there()), (r"%USERPROFILE%\bin;C:\Go", There::Nothing));
            assert_eq!((choice().as_deref(), environment.get_type("Path").unwrap()), (Some("off"), windows_registry::Type::ExpandString));
            here.add().unwrap();
            assert_eq!((raw(&environment).unwrap().as_str(), choice()), (r"%USERPROFILE%\bin;C:\Go;C:\ForgeTest", None));
            // One that can't be read is never written over.
            user.create("Environment").unwrap().set_u32("Path", 1).unwrap();
            assert!(here.add().is_err() && environment.get_u32("Path").unwrap() == 1);
            CURRENT_USER.remove_tree(&name).unwrap();
        }
    }
}

#[cfg(any(windows, test))]
fn same_folder(a: &str, b: &str) -> bool {
    a.trim_end_matches('\\').eq_ignore_ascii_case(b.trim_end_matches('\\'))
}

/// A PATH with this folder at its end, or without it. Everything else stays as it is written.
#[cfg(any(windows, test))]
fn with_folder(path: &str, folder: &str, on: bool) -> String {
    if on && path.split(';').any(|p| same_folder(p, folder)) {
        return path.into();
    }
    path.split(';').filter(|p| !p.is_empty() && !same_folder(p, folder)).chain(on.then_some(folder)).collect::<Vec<_>>().join(";")
}

/// `%NAME%` as Windows reads it: a name that isn't known stays as it is.
#[cfg(any(windows, test))]
fn expanded(text: &str, value: impl Fn(&str) -> Option<String>) -> String {
    let (mut out, mut rest) = (String::new(), text);
    while let Some((before, after)) = rest.split_once('%') {
        out += before;
        match after.split_once('%').and_then(|(name, then)| Some((value(name)?, then))) {
            Some((known, then)) => (out, rest) = (out + &known, then),
            None => (out, rest) = (out + "%", after),
        }
    }
    out + rest
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_path_of_windows_keeps_what_others_put_there() {
        const FORGE: &str = r"C:\Users\Sam\AppData\Local\Forge";
        let path = r"%USERPROFILE%\bin;C:\Go\bin;";
        let with = with_folder(path, FORGE, true);
        assert_eq!(with, format!(r"%USERPROFILE%\bin;C:\Go\bin;{FORGE}"));
        assert_eq!(with_folder(&with, FORGE, true), with);
        assert_eq!(with_folder(&with, FORGE, false), r"%USERPROFILE%\bin;C:\Go\bin");
        assert_eq!(with_folder(r"c:\users\sam\appdata\local\forge\;C:\Forge", FORGE, false), r"C:\Forge");
        assert_eq!((with_folder("", FORGE, true).as_str(), with_folder("", FORGE, false).as_str()), (FORGE, ""));
        let value = |name: &str| (name == "USERPROFILE").then(|| r"C:\Users\Sam".to_string());
        assert_eq!(expanded(r"%USERPROFILE%\bin;%NOPE%\x;50%", value), r"C:\Users\Sam\bin;%NOPE%\x;50%");
    }

    #[cfg(unix)]
    #[test]
    fn it_says_what_a_terminal_finds() {
        let root = std::env::temp_dir().join(format!("forge-command-say-{}", std::process::id()));
        std::fs::remove_dir_all(&root).ok();
        let program = |path: &str| {
            let path = root.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, "").unwrap();
            std::fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
            path
        };
        let (own, other, place) = (program("forge/forge"), program("foundry/forge"), root.join("bin/forge"));
        let there = || There::Ours(own.clone());
        let said = |first: Option<&Path>, there: &There| {
            let said = say(first, &own, &place, there, Ok("Adds it.".into()));
            (said.works, said.title, said.can)
        };
        assert_eq!(said(None, &There::Nothing), (false, "\"forge\" doesn't work in a terminal yet".into(), Some(Can::Add)));
        let refused = say(None, &own, &place, &There::Nothing, Err("Move it first.".into()));
        assert_eq!((refused.about.as_str(), refused.can), ("Move it first.", None));
        assert_eq!(said(None, &there()), (false, "\"forge\" in a terminal leads nowhere".into(), Some(Can::Add)));
        // A package has it on the PATH already.
        let package = say(Some(&own), &own, &place, &There::Nothing, Ok(String::new()));
        assert!(package.works && package.can.is_none() && package.about.ends_with("came with Forge, so there is nothing to add."));

        std::fs::create_dir_all(root.join("bin")).unwrap();
        std::os::unix::fs::symlink(&own, &place).unwrap();
        assert_eq!(said(Some(&place), &there()), (true, "\"forge\" works in a terminal".into(), Some(Can::Remove)));
        assert_eq!(said(None, &there()), (false, "\"forge\" isn't found in a terminal yet".into(), Some(Can::Remove)));
        assert_eq!(said(Some(&other), &there()), (false, "Another \"forge\" comes first in a terminal".into(), Some(Can::Remove)));
        assert_eq!(said(Some(&other), &There::Nothing), (false, "\"forge\" in a terminal is another program".into(), None));
        assert_eq!(said(None, &There::Other("x".into())), (false, "\"forge\" doesn't work in a terminal".into(), None));

        // The first one that can be run counts.
        std::fs::create_dir_all(root.join("notes/forge")).unwrap();
        std::fs::create_dir_all(root.join("text")).unwrap();
        std::fs::write(root.join("text/forge"), "").unwrap();
        let folders = ["notes", "text", "none", "foundry", "forge"].map(|f| root.join(f));
        assert_eq!(first(&folders), Some(other));
        assert_eq!(first(&[PathBuf::from("bin")]), None);
        std::fs::remove_dir_all(root).unwrap();
    }
}
