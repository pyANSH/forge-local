//! One small background process per running project. It renews AWS credentials before they end and closes links on
//! time, also when no Forge window is open. It ends when the project stops.

use crate::docker::{Docker, command};
use crate::model::{Store, data_dir, lock_named};
use crate::{aws, run, share};
use anyhow::Result;
use std::process::{Child, Stdio};
use std::time::{Duration, Instant};

const RENEW_EVERY: Duration = Duration::from_secs(5 * 60);

/// The command line program, which sits next to the window's program.
pub fn program() -> Result<std::path::PathBuf> {
    let own = std::env::current_exe()?;
    let beside = own.with_file_name(format!("forge{}", std::env::consts::EXE_SUFFIX));
    Ok(if beside.exists() { beside } else { own })
}

/// Starts the keeper, apart from this terminal or agent so it outlives both. A second one ends by itself.
pub fn spawn(project: &str) -> Result<()> {
    #[cfg(windows)]
    keep_output_to_ourselves();
    let mut command = command(&program()?.to_string_lossy());
    command.args(["keep", project]).current_dir(data_dir()?).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    let mut child = command.spawn()?;
    // A long-lived parent has to collect it, or it stays in the process list when it ends.
    std::thread::spawn(move || child.wait());
    Ok(())
}

/// Windows hands every open pipe to a new program, so whoever reads this command's output would wait for the keeper.
#[cfg(windows)]
pub fn keep_output_to_ourselves() {
    use std::os::windows::io::{AsRawHandle, RawHandle};
    unsafe extern "system" {
        fn SetHandleInformation(handle: RawHandle, mask: u32, flags: u32) -> i32;
    }
    const INHERIT: u32 = 1;
    for handle in [std::io::stdin().as_raw_handle(), std::io::stdout().as_raw_handle(), std::io::stderr().as_raw_handle()] {
        // SAFETY: these are this program's own standard handles; for one that is missing the call only fails.
        unsafe { SetHandleInformation(handle, INHERIT, 0) };
    }
}

pub fn keep(project: &str) -> Result<()> {
    let dir = data_dir()?;
    // The keeper of an earlier start may just be ending.
    let end = Instant::now() + Duration::from_secs(20);
    let _only_one = loop {
        match lock_named(&dir, &format!("keep-{project}")) {
            Ok(lock) => break lock,
            Err(_) if Instant::now() < end => std::thread::sleep(Duration::from_secs(1)),
            Err(_) => return Ok(()),
        }
    };
    let _awake = Store::open()?.docker(project).ok().and_then(|d| stay_awake(&d));
    let mut renewed = Instant::now();
    let mut misses = 0;
    // Between the two halves of a switch nothing runs for a moment, and Docker may be restarting.
    while misses < 3 {
        std::thread::sleep(Duration::from_secs(5));
        let mut store = Store::open()?;
        share::close_expired(&mut store).ok();
        let Ok(env) = run::current(&store, project) else {
            misses += 1;
            continue;
        };
        misses = 0;
        if renewed.elapsed() > RENEW_EVERY {
            renewed = Instant::now();
            // The sign-in itself can have ended; the app's own error then says so.
            aws::renew(&store, project, &env).ok();
        }
    }
    Ok(())
}

/// Windows shuts a WSL distribution down when nothing from Windows uses it, containers included.
/// `cat` waits on a pipe that closes with the keeper, so a killed keeper (an update does that) leaves nothing behind.
fn stay_awake(d: &Docker) -> Option<Awake> {
    let Docker::Wsl(distribution) = d else { return None };
    command("wsl.exe").args(["-d", distribution, "--exec", "cat"]).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().ok().map(Awake)
}

struct Awake(Child);

impl Drop for Awake {
    fn drop(&mut self) {
        self.0.kill().ok();
        self.0.wait().ok();
    }
}
