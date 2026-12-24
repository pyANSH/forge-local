//! Whether heavy commands are limited now: the computer saves power, or Orbit is in gaming mode. Everything here is a
//! guess at best: a question that takes too long or fails counts as "no", never as an error.

use crate::docker::{Docker, command};
use crate::model::{Caps, Limits, Store, data_dir, write_private};
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// How long an answer counts.
const FRESH: u64 = 15;
/// Forge's name in Orbit.
const ORBIT_ID: &str = "app.forge";

/// What a limited container gets, and why.
#[derive(Clone, Debug, PartialEq)]
pub struct Limit {
    pub cpus: f64,
    pub memory: String,
    pub reason: String,
}

impl Limit {
    /// `limited to 2 CPUs and 2g: power saver is on`
    pub fn said(&self) -> String {
        let cpus = if self.cpus.fract() == 0.0 { format!("{}", self.cpus as u64) } else { format!("{}", self.cpus) };
        format!("limited to {cpus} CPU{} and {}: {}", if self.cpus == 1.0 { "" } else { "s" }, self.memory, self.reason)
    }
}

/// Why a command runs limited, or `None` when it runs as usual. `saver` and `gaming` are what the computer says now.
pub fn why_limited(heavy: bool, asked: bool, saver: bool, gaming: Option<bool>, settings: &Limits) -> Option<String> {
    if asked {
        Some("it was asked for".into())
    } else if heavy && saver && settings.power_saver {
        Some("power saver is on".into())
    } else if heavy && gaming == Some(true) && settings.gaming {
        Some("gaming mode is on".into())
    } else {
        None
    }
}

/// The limits of a project: its own, else those of the settings.
pub fn caps(store: &Store, project: &str) -> Caps {
    let own = store.state.projects.get(project).and_then(|p| p.limits.clone());
    let all = &store.state.settings.limits;
    own.unwrap_or_else(|| Caps { cpus: all.cpus, memory: all.memory.clone() })
}

/// Whether a command of this project runs limited, and how. Only asks the computer when it matters.
pub fn limit(store: &Store, project: &str, heavy: bool, asked: bool) -> Option<Limit> {
    let settings = &store.state.settings.limits;
    let saver = heavy && settings.power_saver && power_saver();
    let gaming = if heavy && settings.gaming && !saver && !asked { orbit_gaming(store) } else { None };
    let reason = why_limited(heavy, asked, saver, gaming, settings)?;
    let caps = caps(store, project);
    Some(Limit { cpus: caps.cpus, memory: caps.memory, reason })
}

/// The same limits again, for a container that was started with them.
pub fn again(store: &Store, project: &str, reason: &str) -> Option<Limit> {
    let caps = caps(store, project);
    (!reason.is_empty()).then(|| Limit { cpus: caps.cpus, memory: caps.memory, reason: reason.into() })
}

#[derive(Serialize, Deserialize, Default, Clone, Copy)]
struct Seen {
    at: u64,
    #[serde(default)]
    saver: Option<bool>,
    #[serde(default)]
    gaming: Option<Option<bool>>,
}

static SEEN: Mutex<Option<Seen>> = Mutex::new(None);

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn seen_file() -> Option<PathBuf> {
    Some(data_dir().ok()?.join("power.json"))
}

/// The last answers, from this process or, for a short command, from the one before.
fn seen() -> Seen {
    let mut last = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    let fresh = |s: &Seen| now().saturating_sub(s.at) < FRESH;
    if let Some(s) = last.filter(fresh) {
        return s;
    }
    let s = seen_file().and_then(|f| std::fs::read(f).ok()).and_then(|b| serde_json::from_slice::<Seen>(&b).ok()).filter(fresh).unwrap_or(Seen { at: now(), ..Default::default() });
    *last = Some(s);
    s
}

fn remember(change: impl FnOnce(&mut Seen)) {
    let mut s = seen();
    change(&mut s);
    *SEEN.lock().unwrap_or_else(|e| e.into_inner()) = Some(s);
    if let (Some(file), Ok(bytes)) = (seen_file(), serde_json::to_vec(&s)) {
        write_private(&file, &bytes).ok();
    }
}

/// Forgets the answers, so the next question goes to the computer and to Orbit again.
pub fn forget_seen() {
    *SEEN.lock().unwrap_or_else(|e| e.into_inner()) = None;
    if let Some(file) = seen_file() {
        std::fs::remove_file(file).ok();
    }
}

/// The computer saves power now: power saver, low power mode or battery saver.
pub fn power_saver() -> bool {
    if let Some(saver) = seen().saver {
        return saver;
    }
    let saver = ask_power_saver();
    remember(|s| s.saver = Some(saver));
    saver
}

/// What a program prints, when it ends in time.
fn output_within(program: &str, args: &[&str], limit: Duration) -> Option<String> {
    let mut child = command(program).args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    let mut out = child.stdout.take()?;
    let reading = std::thread::spawn(move || {
        let mut text = String::new();
        out.read_to_string(&mut text).ok();
        text
    });
    let end = Instant::now() + limit;
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => return reading.join().ok(),
            Ok(Some(_)) | Err(_) => return None,
            Ok(None) if Instant::now() > end => {
                child.kill().ok();
                child.wait().ok();
                return None;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(20)),
        }
    }
}

/// `/sys/firmware/acpi/platform_profile` or `powerprofilesctl get`.
pub fn is_low_profile(text: &str) -> bool {
    matches!(text.trim(), "low-power" | "power-saver" | "quiet")
}

/// `pmset -g`: ` lowpowermode         1`
pub fn is_low_power_mode(pmset: &str) -> bool {
    pmset.lines().any(|l| {
        let mut words = l.split_whitespace();
        words.next().is_some_and(|w| w.eq_ignore_ascii_case("lowpowermode")) && words.next() == Some("1")
    })
}

/// Linux inside WSL: the processor is Windows' too.
pub fn is_wsl() -> bool {
    cfg!(target_os = "linux") && (std::env::var_os("WSL_DISTRO_NAME").is_some() || std::fs::read_to_string("/proc/version").is_ok_and(|v| v.to_lowercase().contains("microsoft")))
}

/// Asks Windows for SYSTEM_POWER_STATUS from inside WSL. Its fourth byte is SystemStatusFlag: 1 while battery saver is on.
#[cfg(not(any(windows, target_os = "macos")))]
const WINDOWS_SAVER: &str = "Add-Type -Namespace F -Name P -MemberDefinition '[DllImport(\"kernel32.dll\")] public static extern bool GetSystemPowerStatus(byte[] s);'; $b = New-Object byte[] 12; [void][F.P]::GetSystemPowerStatus($b); $b[3]";

fn ask_power_saver() -> bool {
    #[cfg(windows)]
    {
        windows_saver()
    }
    #[cfg(target_os = "macos")]
    {
        output_within("pmset", &["-g"], Duration::from_secs(2)).is_some_and(|t| is_low_power_mode(&t))
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        if is_wsl() {
            return output_within("powershell.exe", &["-NoProfile", "-NonInteractive", "-Command", WINDOWS_SAVER], Duration::from_secs(6)).is_some_and(|t| t.trim() == "1");
        }
        std::fs::read_to_string("/sys/firmware/acpi/platform_profile").is_ok_and(|t| is_low_profile(&t))
            || output_within("powerprofilesctl", &["get"], Duration::from_secs(2)).is_some_and(|t| is_low_profile(&t))
    }
}

#[cfg(windows)]
fn windows_saver() -> bool {
    #[repr(C)]
    #[derive(Default)]
    #[allow(dead_code)]
    struct PowerStatus {
        ac_line: u8,
        battery_flag: u8,
        battery_percent: u8,
        system_status: u8,
        battery_seconds: u32,
        battery_full_seconds: u32,
    }
    unsafe extern "system" {
        fn GetSystemPowerStatus(status: *mut PowerStatus) -> i32;
    }
    let mut status = PowerStatus::default();
    // SAFETY: the struct has the layout of SYSTEM_POWER_STATUS and lives until the call returns.
    unsafe { GetSystemPowerStatus(&mut status) != 0 && status.system_status == 1 }
}

// ---- Orbit (its docs/PROTOCOL.md 36 and 40, docs/EXTENSIONS.md) ----

/// A program that comes with Windows, as WSL starts it. The PATH in there doesn't always hold those of Windows.
fn system32(program: &str) -> String {
    let full = format!("/mnt/c/Windows/System32/{program}");
    if Path::new(&full).exists() { full } else { program.into() }
}

/// The settings folder of the Windows user this WSL belongs to. Another account's Orbit must not get the key.
fn windows_settings() -> Option<PathBuf> {
    static FOUND: OnceLock<PathBuf> = OnceLock::new();
    if FOUND.get().is_none() {
        // 65001 is UTF-8, for names with other letters.
        let said = output_within(&system32("cmd.exe"), &["/c", "chcp 65001>nul&echo %APPDATA%"], Duration::from_secs(3))?;
        FOUND.set(settings_place(&said)?).ok();
    }
    FOUND.get().cloned()
}

/// `C:\Users\Sam\AppData\Roaming` as WSL sees it. `%APPDATA%` itself comes back when Windows doesn't know it.
fn settings_place(said: &str) -> Option<PathBuf> {
    Docker::Wsl(String::new()).path(Path::new(said.trim())).ok().map(PathBuf::from)
}

/// Where Orbit says it listens: `endpoint.json` in its folder. Inside WSL, Orbit on Windows counts too.
fn endpoint_files() -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = dirs::config_dir().map(|d| d.join(if cfg!(target_os = "linux") { "orbit" } else { "Orbit" }).join("endpoint.json")).into_iter().collect();
    if is_wsl() {
        out.extend(windows_settings().map(|d| d.join("Orbit/endpoint.json")).filter(|p| p.is_file()));
    }
    out
}

/// `http://127.0.0.1:17800` → the address, only when it is this computer's own.
pub fn loopback(url: &str) -> Option<SocketAddr> {
    let rest = url.strip_prefix("http://")?.trim_end_matches('/');
    let (host, port) = rest.rsplit_once(':')?;
    let port: u16 = port.parse().ok()?;
    let ip: std::net::IpAddr = match host {
        "localhost" => [127, 0, 0, 1].into(),
        host => host.trim_matches(['[', ']']).parse().ok()?,
    };
    ip.is_loopback().then(|| SocketAddr::new(ip, port))
}

/// A program with this number runs. From WSL, it is Windows that is asked.
fn alive(pid: u64, windows: bool) -> bool {
    if windows && !cfg!(windows) {
        let filter = format!("PID eq {pid}");
        return output_within(&system32("tasklist.exe"), &["/FI", &filter, "/NH", "/FO", "CSV"], Duration::from_secs(3)).is_some_and(|t| t.contains(&format!("\"{pid}\"")));
    }
    #[cfg(target_os = "linux")]
    {
        std::path::Path::new(&format!("/proc/{pid}")).exists()
    }
    #[cfg(target_os = "macos")]
    {
        unsafe extern "C" {
            fn kill(pid: i32, signal: i32) -> i32;
        }
        // SAFETY: signal 0 only asks whether the process exists.
        i32::try_from(pid).is_ok_and(|p| unsafe { kill(p, 0) } == 0)
    }
    #[cfg(windows)]
    {
        unsafe extern "system" {
            fn OpenProcess(access: u32, inherit: i32, pid: u32) -> isize;
            fn GetExitCodeProcess(process: isize, code: *mut u32) -> i32;
            fn CloseHandle(handle: isize) -> i32;
        }
        let Ok(pid) = u32::try_from(pid) else { return false };
        // SAFETY: the handle is checked and closed; the code lives until the call returns.
        unsafe {
            let process = OpenProcess(0x1000, 0, pid);
            if process == 0 {
                return false;
            }
            let mut code = 0u32;
            let running = GetExitCodeProcess(process, &mut code) != 0 && code == 259;
            CloseHandle(process);
            running
        }
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    false
}

/// The Orbit that runs on this computer now.
fn orbit_address() -> Option<SocketAddr> {
    endpoint_files().into_iter().find_map(|file| {
        let found: Value = serde_json::from_slice(&std::fs::read(&file).ok()?).ok()?;
        let address = loopback(found["url"].as_str()?)?;
        alive(found["pid"].as_u64()?, file.starts_with("/mnt/")).then_some(address)
    })
}

/// One request to Orbit's API for local programs. HTTP/1.0, so the answer comes whole.
fn ask_orbit(address: SocketAddr, method: &str, path: &str, token: Option<&str>, body: Option<&Value>) -> Result<(u16, Value)> {
    let mut stream = TcpStream::connect_timeout(&address, Duration::from_secs(1)).context("Orbit isn't running")?;
    stream.set_read_timeout(Some(Duration::from_secs(4)))?;
    stream.set_write_timeout(Some(Duration::from_secs(4)))?;
    let body = body.map(Value::to_string).unwrap_or_default();
    let mut request = format!("{method} /api/x/v1{path} HTTP/1.0\r\nHost: {address}\r\nX-Orbit-Extension: 1\r\nContent-Type: application/json\r\nContent-Length: {}\r\n", body.len());
    if let Some(token) = token {
        request += &format!("Authorization: Bearer {token}\r\n");
    }
    request += "\r\n";
    request += &body;
    stream.write_all(request.as_bytes())?;
    let mut answer = Vec::new();
    stream.take(1 << 20).read_to_end(&mut answer)?;
    let text = String::from_utf8_lossy(&answer);
    let (head, rest) = text.split_once("\r\n\r\n").context("Orbit gave no answer")?;
    let status = head.split_whitespace().nth(1).and_then(|s| s.parse().ok()).context("Orbit gave no answer")?;
    Ok((status, serde_json::from_str(rest).unwrap_or(Value::Null)))
}

/// Gaming mode in Orbit: `None` when there is no Orbit, Forge isn't connected to it, or Orbit doesn't say.
pub fn orbit_gaming(store: &Store) -> Option<bool> {
    if let Some(gaming) = seen().gaming {
        return gaming;
    }
    let gaming = ask_gaming(store);
    remember(|s| s.gaming = Some(gaming));
    gaming
}

fn ask_gaming(store: &Store) -> Option<bool> {
    let token = store.vault.unseal(store.state.orbit.as_deref()?, "orbit").ok()?;
    let address = orbit_address()?;
    let (status, me) = ask_orbit(address, "GET", "/me", Some(&token), None).ok()?;
    if status != 200 {
        return None;
    }
    // Status.gaming of this PC: on `/me` itself, or on this PC among the devices.
    if let Some(gaming) = me["gaming"].as_bool() {
        return Some(gaming);
    }
    let device = me["orbit"]["device"].as_str()?;
    let (status, devices) = ask_orbit(address, "GET", "/devices", Some(&token), None).ok()?;
    let this = devices.as_array().filter(|_| status == 200)?.iter().find(|d| d["id"].as_str() == Some(device))?;
    this["gaming"].as_bool()
}

/// Asks Orbit to let Forge in. Orbit shows the question on its island; this waits until the person answers there.
pub fn orbit_connect(store: &mut Store, say: &(dyn Fn(&str) + Sync)) -> Result<()> {
    let address = orbit_address().context("Orbit isn't running on this computer")?;
    let manifest = json!({"id": ORBIT_ID, "name": "Forge", "version": env!("CARGO_PKG_VERSION"), "description": "Runs projects in Docker. Asks whether gaming mode is on, to keep heavy builds small meanwhile.", "icon": "hammer", "permissions": ["devices"]});
    let (status, asked) = ask_orbit(address, "POST", "/connect", None, Some(&manifest))?;
    if status != 202 {
        bail!("Orbit refused: {}", asked["error"].as_str().unwrap_or(&format!("answer {status}")));
    }
    let (request, poll) = (asked["request"].as_str().context("Orbit's answer")?, asked["poll"].as_str().context("Orbit's answer")?);
    say("Allow Forge in Orbit: on its island, or in Settings, Extensions");
    let end = Instant::now() + Duration::from_secs(asked["expiresIn"].as_u64().unwrap_or(300));
    while Instant::now() < end {
        std::thread::sleep(Duration::from_millis(1500));
        let (status, answer) = ask_orbit(address, "GET", &format!("/connect/{request}"), Some(poll), None)?;
        match status {
            202 => continue,
            200 => {
                let token = answer["token"].as_str().context("Orbit gave no key")?.to_string();
                store.change(|s, vault| {
                    s.orbit = Some(vault.seal(&token, "orbit")?);
                    Ok(())
                })?;
                forget_seen();
                return Ok(());
            }
            403 => bail!("Orbit said no"),
            _ => bail!("the question in Orbit ended without an answer"),
        }
    }
    bail!("nobody answered in Orbit within five minutes")
}

pub fn orbit_forget(store: &mut Store) -> Result<()> {
    store.change(|s, _| {
        s.orbit = None;
        Ok(())
    })?;
    forget_seen();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn heavy_commands_are_limited_only_when_it_counts() {
        let on = Limits::default();
        assert_eq!(why_limited(false, false, true, Some(true), &on), None);
        assert_eq!(why_limited(true, false, false, None, &on), None);
        assert_eq!(why_limited(true, false, true, None, &on).as_deref(), Some("power saver is on"));
        assert_eq!(why_limited(true, false, false, Some(true), &on).as_deref(), Some("gaming mode is on"));
        assert_eq!(why_limited(false, true, false, None, &on).as_deref(), Some("it was asked for"));
        let off = Limits { power_saver: false, gaming: false, ..Limits::default() };
        assert_eq!(why_limited(true, false, true, Some(true), &off), None);
        assert_eq!(why_limited(true, true, false, None, &off).as_deref(), Some("it was asked for"));
        let limit = Limit { cpus: 2.0, memory: "2g".into(), reason: "power saver is on".into() };
        assert_eq!(limit.said(), "limited to 2 CPUs and 2g: power saver is on");
        assert_eq!(Limit { cpus: 1.5, ..limit }.said(), "limited to 1.5 CPUs and 2g: power saver is on");
    }

    #[test]
    fn power_saver_is_read_from_what_the_system_says() {
        assert!(is_low_profile("low-power\n") && is_low_profile("power-saver") && !is_low_profile("balanced") && !is_low_profile("performance"));
        let pmset = "System-wide power settings:\nCurrently in use:\n standby              1\n lowpowermode         1\n sleep                1\n";
        assert!(is_low_power_mode(pmset));
        assert!(!is_low_power_mode(&pmset.replace("lowpowermode         1", "lowpowermode         0")));
        assert!(!is_low_power_mode(" powermode 1\n"));
    }

    #[test]
    fn only_orbit_on_this_computer_gets_the_key() {
        assert_eq!(loopback("http://127.0.0.1:17800"), Some(SocketAddr::from(([127, 0, 0, 1], 17800))));
        assert!(loopback("http://localhost:17800/").is_some() && loopback("http://[::1]:17800").is_some());
        for far in ["http://192.168.1.2:17800", "https://127.0.0.1:17800", "http://example.com:80", "http://127.0.0.1"] {
            assert!(loopback(far).is_none(), "{far}");
        }
        assert_eq!(settings_place("C:\\Users\\Sam O'Neil\\AppData\\Roaming\r\n"), Some("/mnt/c/Users/Sam O'Neil/AppData/Roaming".into()));
        assert!(settings_place("%APPDATA%\r\n").is_none() && settings_place("\\\\server\\share").is_none());
    }
}
