//! What the engine answers, as the window needs it.

use serde::Deserialize;
use serde_json::Value;
use std::collections::BTreeMap;

#[derive(Deserialize, Clone, Default, PartialEq)]
pub struct Computers {
    pub own: String,
    pub computers: Vec<Named>,
}
#[derive(Deserialize, Clone, PartialEq)]
pub struct Named {
    pub key: String,
    pub name: String,
    #[serde(default)]
    pub seen: u64,
    /// What runs on that computer opens here too, at the same ports.
    #[serde(default)]
    pub sync: bool,
}

#[derive(Deserialize, Clone, PartialEq)]
pub struct Overview {
    #[serde(default)]
    pub version: String,
    pub problems: Vec<String>,
    pub projects: Vec<Project>,
    /// What waits for a person there. An older Forge asks at the terminal.
    #[serde(default)]
    pub approvals: Vec<Approval>,
}
/// The question of a command that needs a person.
#[derive(Deserialize, Clone, PartialEq)]
pub struct Approval {
    pub id: u64,
    /// One line that ends in a question mark.
    pub title: String,
    pub text: String,
    /// The word to type.
    #[serde(default)]
    pub typed: Option<String>,
    #[serde(default)]
    pub danger: bool,
    /// Seconds since 1970.
    #[serde(default)]
    pub asked: u64,
    /// The command as it was typed, and its folder.
    #[serde(default)]
    pub by: String,
}
#[derive(Deserialize, Clone, PartialEq)]
pub struct Project {
    pub project: String,
    pub folder: String,
    pub last_env: Option<String>,
    pub apps: Vec<Part>,
    pub envs: Vec<Kept>,
    pub running: Option<Running>,
}
#[derive(Deserialize, Clone, PartialEq)]
pub struct Part {
    pub app: String,
    pub up: bool,
}
#[derive(Deserialize, Clone, PartialEq)]
pub struct Kept {
    pub env: String,
    pub protected: bool,
}
#[derive(Deserialize, Clone, PartialEq)]
pub struct Running {
    pub env: String,
    pub up: usize,
    pub all: usize,
}
impl Project {
    /// The word the theme has a colour for.
    pub fn state(&self) -> &'static str {
        match &self.running {
            None => "stopped",
            Some(r) if r.up < r.all => "crashed",
            Some(_) => "running",
        }
    }
    pub fn is_protected(&self, env: &str) -> bool {
        self.envs.iter().any(|e| e.env == env && e.protected)
    }
    /// What "Start" starts: the environment of last time, or the only one.
    pub fn next(&self) -> Option<&str> {
        self.last_env.as_deref().or(match &self.envs[..] { [one] => Some(&one.env), _ => None })
    }
}

#[derive(Deserialize, Clone, PartialEq)]
pub struct Info {
    pub project: String,
    pub folder: String,
    pub apps: Vec<App>,
    pub envs: Vec<Env>,
    /// Another computer can have a Forge from before there were buttons.
    #[serde(default)]
    pub buttons: Option<Vec<Button>>,
    #[serde(default)]
    pub init: Option<Vec<Step>>,
    /// Its own limits for heavy work, instead of those in the settings.
    #[serde(default)]
    pub limits: Option<Caps>,
    /// Its `.env` files that are in the vault now.
    #[serde(default)]
    pub vaulted: Vec<Vaulted>,
}
#[derive(Deserialize, Clone, PartialEq)]
pub struct Vaulted {
    pub path: String,
    pub env: Option<String>,
}
/// What a fresh clone needs before its apps can start.
#[derive(Deserialize, Clone, PartialEq, Default)]
#[serde(default)]
pub struct Step {
    pub name: String,
    pub app: String,
    pub command: String,
    pub makes: Vec<String>,
    pub from: Vec<String>,
    pub agent: bool,
    pub heavy: bool,
    pub risky: bool,
    pub due: bool,
}

/// What a look at a folder or a clone brought up.
#[derive(Deserialize)]
pub struct Looked {
    pub path: String,
    pub found: Vec<Found>,
}
#[derive(Deserialize, Clone)]
pub struct Found {
    pub name: String,
    pub path: String,
    pub apps: Vec<String>,
    pub env_files: Vec<String>,
    pub known: Option<String>,
}
/// Something that can be deleted and made again.
#[derive(Deserialize, Clone)]
pub struct Item {
    pub id: String,
    pub project: String,
    pub name: String,
    pub about: String,
    pub bytes: u64,
    pub usual: bool,
}
pub fn size(bytes: u64) -> String {
    let mb = bytes as f64 / 1024.0 / 1024.0;
    if mb >= 1000.0 { format!("{:.1} GB", mb / 1024.0) } else { format!("{mb:.0} MB") }
}
#[derive(Deserialize, Clone, PartialEq)]
pub struct App {
    pub app: String,
    pub run: String,
    /// The start command it runs with now, when it isn't the usual one.
    #[serde(default)]
    pub now: Option<String>,
    pub needs: Vec<String>,
    #[serde(default)]
    pub scripts: Vec<Script>,
}
#[derive(Deserialize, Clone, PartialEq)]
pub struct Script {
    pub name: String,
    pub text: String,
    pub serves: bool,
    #[serde(default)]
    pub careful: bool,
    #[serde(default)]
    pub risky: bool,
}
#[derive(Deserialize, Clone, PartialEq, Default)]
#[serde(default)]
pub struct Button {
    pub name: String,
    pub about: String,
    pub start: Vec<String>,
    pub commands: BTreeMap<String, String>,
    pub app: Option<String>,
    pub command: Option<String>,
    pub agent: bool,
    pub heavy: bool,
    pub risky: bool,
}
impl Button {
    pub fn does(&self) -> String {
        match (&self.app, &self.command) {
            (Some(app), Some(command)) => format!("{command} in {app}"),
            _ => format!("Starts {}", self.start.iter().map(|a| self.commands.get(a).map_or(a.clone(), |c| format!("{a} with {c}"))).collect::<Vec<_>>().join(", ")),
        }
    }
}
#[derive(Deserialize, Clone, PartialEq)]
pub struct Env {
    pub env: String,
    pub protected: bool,
    pub aws: Option<String>,
    pub region: Option<String>,
    pub tunnels: Vec<String>,
    pub services: Vec<Service>,
    pub variables: Vec<Variable>,
    pub seed: Option<Seed>,
    pub points: Vec<String>,
}
#[derive(Deserialize, Clone, PartialEq)]
pub struct Service {
    pub service: String,
    pub place: String,
    pub chosen: bool,
}
#[derive(Deserialize, Clone, PartialEq)]
pub struct Variable {
    pub app: String,
    pub name: String,
}
#[derive(Deserialize, Clone, PartialEq)]
pub struct Seed {
    pub app: String,
    pub command: String,
}
impl Env {
    pub fn summary(&self) -> String {
        let real: Vec<&str> = self.services.iter().filter(|s| s.place == "remote").map(|s| s.service.as_str()).collect();
        if real.is_empty() { "everything local".into() } else { format!("real {}", real.join(", ")) }
    }
}

#[derive(Deserialize, Clone, PartialEq)]
pub struct Status {
    pub environment: String,
    pub apps: Vec<AppStatus>,
    pub services: Vec<String>,
    #[serde(default)]
    pub shared: Vec<String>,
    #[serde(default)]
    pub notes: Vec<String>,
}
#[derive(Deserialize, Clone, PartialEq)]
pub struct AppStatus {
    pub app: String,
    pub state: String,
    pub address: Option<String>,
    /// Where an app of another computer is open on this one.
    #[serde(default)]
    pub here: Option<String>,
    pub problem: Option<String>,
    /// Why it was started with limits.
    #[serde(default)]
    pub limited: Option<String>,
}
impl Status {
    pub fn running(&self) -> Option<&str> {
        (self.environment != "not running").then_some(self.environment.as_str())
    }
    /// Everything that has a log.
    pub fn parts(&self) -> Vec<String> {
        self.apps.iter().map(|a| a.app.clone()).chain(self.services.iter().filter(|s| !s.contains("tunnel")).filter_map(|s| Some(s.split_once(": ")?.0.to_string()))).collect()
    }
    /// The app a person wants to see: the website, not the API behind it.
    pub fn front(&self) -> Option<&AppStatus> {
        let has = |name: &str, words: &[&str]| words.iter().any(|w| name.to_lowercase().contains(w));
        let mut open = self.apps.iter().filter(|a| a.address.is_some());
        open.clone().find(|a| has(&a.app, &["web", "front", "site", "client", "ui", "app"]) && !has(&a.app, &["api", "server", "back"])).or_else(|| open.next())
    }
}

#[derive(Deserialize, Clone)]
pub struct Devices {
    pub on: bool,
    pub home: Option<bool>,
    pub router: Option<String>,
    pub addresses: Vec<String>,
    pub devices: Vec<Named>,
}
#[derive(Deserialize, Clone)]
pub struct Settings {
    pub windows: bool,
    pub run_in: String,
    pub distributions: Vec<String>,
    pub key_place: String,
}

/// What one running part takes now.
#[derive(Deserialize, Clone, PartialEq)]
pub struct Usage {
    pub part: String,
    pub role: String,
    /// Percent of one processor.
    pub cpu: f64,
    /// `120MiB / 2GiB`
    pub memory: String,
}
impl Usage {
    /// `4% CPU · 120 MiB`
    pub fn said(&self) -> String {
        let used = self.memory.split(" / ").next().unwrap_or_default().trim();
        let used = used.find(|c: char| c.is_ascii_alphabetic()).map_or(used.to_string(), |at| format!("{} {}", &used[..at], &used[at..]));
        format!("{:.0}% CPU · {used}", self.cpu)
    }
}

/// CPU and memory for limited work.
#[derive(Deserialize, Clone, PartialEq, Debug)]
pub struct Caps {
    pub cpus: f64,
    pub memory: String,
}
impl Caps {
    /// `2 CPUs and 2g`
    pub fn said(&self) -> String {
        format!("{} CPU{} and {} of memory", self.cpus, if self.cpus == 1.0 { "" } else { "s" }, self.memory)
    }
}
#[derive(Deserialize, Clone, PartialEq, Debug)]
pub struct LimitSettings {
    pub cpus: f64,
    pub memory: String,
    pub power_saver: bool,
    pub gaming: bool,
}
/// The limits, and whether they count now.
#[derive(Deserialize, Clone, PartialEq, Debug)]
pub struct Limits {
    pub power_saver: bool,
    /// Not known without Orbit.
    pub gaming: Option<bool>,
    pub orbit_connected: bool,
    pub limits: LimitSettings,
    #[serde(default)]
    pub project: Option<Caps>,
}
impl Limits {
    /// Why heavy work is limited now, if it is.
    pub fn now(&self) -> Option<&'static str> {
        if self.power_saver && self.limits.power_saver {
            Some("power saver is on")
        } else if self.gaming == Some(true) && self.limits.gaming {
            Some("Orbit gaming mode is on")
        } else {
            None
        }
    }
    /// What heavy work of the project gets.
    pub fn caps(&self) -> Caps {
        self.project.clone().unwrap_or(Caps { cpus: self.limits.cpus, memory: self.limits.memory.clone() })
    }
}

/// Whether agents may do for a while what otherwise waits for a person.
#[derive(Deserialize, Clone, PartialEq, Debug, Default)]
pub struct Bypass {
    pub on: bool,
    /// Seconds since 1970.
    #[serde(default)]
    pub until: Option<u64>,
}
impl Bypass {
    /// Until when, if it is on: `14:30`.
    pub fn until(&self) -> Option<String> {
        self.until.filter(|_| self.on).map(clock)
    }
}

/// What bypass mode let through, and when it was turned on or off.
#[derive(Deserialize, Clone, PartialEq, Debug)]
pub struct Activity {
    pub at: u64,
    #[serde(default)]
    pub project: String,
    pub what: String,
}

/// A moment in local time: `14:30`, or `Dec 22 14:30` when it isn't today.
pub fn clock(at: u64) -> String {
    let Ok(t) = jiff::Timestamp::from_second(at as i64) else { return String::new() };
    let zone = jiff::tz::TimeZone::system();
    let (then, now) = (t.to_zoned(zone.clone()), jiff::Timestamp::now().to_zoned(zone));
    if then.date() == now.date() || at > now.timestamp().as_second() as u64 { then.strftime("%H:%M").to_string() } else { then.strftime("%b %-d %H:%M").to_string() }
}

/// A folder without the part everyone's folders start with.
pub fn short(folder: &str) -> String {
    let mut path = folder.replace('\\', "/");
    for start in ["//wsl.localhost/", "//wsl$/"] {
        if let Some(rest) = path.strip_prefix(start) {
            path = rest.split_once('/').map_or(String::new(), |(_, p)| format!("/{p}"));
        }
    }
    let home = match path.split('/').collect::<Vec<_>>()[..] {
        ["", "home" | "Users", name, ..] => 6 + name.len() + usize::from(path.starts_with("/Users")),
        [drive, "Users", name, ..] if drive.ends_with(':') => drive.len() + 7 + name.len(),
        _ => return path,
    };
    format!("~{}", &path[home..])
}

/// "3 days ago", from a time in seconds.
pub fn ago(then: u64) -> String {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let (n, unit) = match now.saturating_sub(then) {
        s @ 0..=89 => return if s < 30 { "just now".into() } else { "a minute ago".into() },
        s @ 90..=5399 => (s.div_ceil(60), "minutes"),
        s @ 5400..=129_599 => (s.div_ceil(3600), "hours"),
        s => (s / 86400, "days"),
    };
    format!("{n} {unit} ago")
}

pub fn read<T: serde::de::DeserializeOwned>(value: Value) -> Result<T, String> {
    serde_json::from_value(value).map_err(|e| format!("Forge gave an answer this window doesn't know: {e}"))
}

#[cfg(test)]
mod tests {
    #[test]
    fn folders_are_short() {
        for (long, short) in [(r"\\wsl.localhost\Ubuntu-20.04\home\me\work\shop", "~/work/shop"), (r"C:\Users\Me\shop", "~/shop"), ("/Users/me/shop", "~/shop"), ("/home/me", "~"), ("/srv/shop", "/srv/shop")] {
            assert_eq!(super::short(long), short);
        }
    }
}
