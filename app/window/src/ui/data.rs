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
