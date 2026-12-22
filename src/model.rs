//! What Forge remembers: projects, their apps and their environments. One JSON file; values inside it are sealed.

use crate::docker::Docker;
use crate::vault::{Vault, hex, random};
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

/// Variables under this key go to every app of the project.
pub const ALL_APPS: &str = "*";

#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
pub struct State {
    pub projects: BTreeMap<String, Project>,
    pub settings: Settings,
    /// This computer's or phone's own key for talking to paired ones. Sealed.
    pub identity: Option<String>,
    /// Who may control this computer, by public key.
    pub devices: BTreeMap<String, Device>,
    /// Computers that this one controls, by public key.
    pub computers: BTreeMap<String, Computer>,
}

#[derive(Serialize, Deserialize, Clone, Default)]
#[serde(default)]
pub struct Settings {
    /// Windows only, for projects added from now on: `wsl:<distribution>`, `windows`, or empty for "where its files are".
    pub run_in: String,
    /// Forge was set to start with the computer once; after that it is the user's choice.
    pub starts_with_computer: bool,
    /// Paired devices may connect.
    pub devices: bool,
    /// The home networks paired devices may connect from, by the hardware address of the router.
    pub home: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct Device {
    pub name: String,
    pub added: u64,
    #[serde(default)]
    pub seen: u64,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct Computer {
    pub name: String,
    pub addresses: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct Project {
    pub root: PathBuf,
    pub apps: BTreeMap<String, App>,
    #[serde(default)]
    pub envs: BTreeMap<String, Env>,
    #[serde(default)]
    pub last_env: Option<String>,
    /// Ports open to the user's own Tailscale devices.
    #[serde(default)]
    pub tailnet: Vec<u16>,
    /// Which Docker runs it, on Windows: `wsl:<distribution>`. Fixed when the project is added, because its local
    /// data lives there.
    #[serde(default)]
    pub place: String,
    /// What a person can do with one press, by the words on the button.
    #[serde(default)]
    pub buttons: BTreeMap<String, Button>,
    /// What the last start was asked for, so a restart and a share keep to it.
    #[serde(default)]
    pub now: Choice,
}

/// Which apps to start and how, when it isn't all of them in their usual way.
#[derive(Serialize, Deserialize, Clone, Default, Debug, PartialEq)]
#[serde(default)]
pub struct Choice {
    pub only: Vec<String>,
    /// Another start command, by app.
    pub commands: BTreeMap<String, String>,
    /// The port that goes with that command, when it says one.
    pub ports: BTreeMap<String, u16>,
}

/// Starts some apps, or runs one command once. Also written in `forge.toml`, so it never holds a secret.
#[derive(Serialize, Deserialize, Clone, Default, Debug, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Button {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub about: String,
    /// Apps to start.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub start: Vec<String>,
    /// Another start command than usual, by app.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub commands: BTreeMap<String, String>,
    /// Or: a command that runs once and ends, with the code of `app`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub app: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    /// Not written by the person at this computer, so `command` runs without their secrets.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub agent: bool,
}

impl Button {
    pub fn check(&self, name: &str, apps: &BTreeMap<String, App>) -> Result<()> {
        if name.trim() != name || name.is_empty() || name.chars().count() > 40 || name.chars().any(char::is_control) {
            bail!("button name \"{name}\": 1 to 40 characters on one line");
        }
        if self.about.chars().count() > 200 {
            bail!("say what \"{name}\" does in 200 characters or less");
        }
        match (&self.app, &self.command) {
            (Some(_), Some(command)) if self.start.is_empty() && self.commands.is_empty() && !command.trim().is_empty() => {}
            (None, None) if !self.start.is_empty() => {}
            _ => bail!("\"{name}\" needs either the apps to start, or one app and a command to run in it"),
        }
        if let Some(unknown) = self.start.iter().chain(&self.app).find(|a| !apps.contains_key(*a)) {
            bail!("\"{name}\": there is no app \"{unknown}\". Known: {}", list(apps.keys()));
        }
        if let Some((app, _)) = self.commands.iter().find(|(a, c)| !self.start.contains(a) || c.trim().is_empty()) {
            bail!("\"{name}\": the command for {app} belongs to no app it starts, or is empty");
        }
        Ok(())
    }
}

/// One app. The same shape is used in a repository's `forge.toml`, so it never holds a secret.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct App {
    /// Folder, relative to the project.
    pub dir: String,
    /// Folder that is shared with the container and where packages install. Only set in a monorepo.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
    pub image: String,
    /// Installs packages. Runs apart from the app, without any of the environment's values.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub install: Option<String>,
    /// Folder that `install` fills. Kept in a Docker volume, so your own copy is left alone.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub packages: Option<String>,
    /// Install again when one of these files changes.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub lock_files: Vec<String>,
    pub run: String,
    /// Changes the database. Only ever run against a local one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub migrate: Option<String>,
    /// `run` changes the database too, so it is refused when the database is remote.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub run_changes_database: bool,
    pub port: u16,
    /// The app ignores the PORT variable (Vite, for example).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub fixed_port: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub extra_ports: Vec<u16>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub needs: Vec<String>,
    /// Variables the app reads, with harmless example values, taken from `.env.example`.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub example: BTreeMap<String, String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub aws_profiles: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memory: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Place {
    Local,
    Remote,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Tunnel {
    /// Port the apps use on localhost.
    pub port: u16,
    /// EC2 instance that Session Manager goes through.
    pub target: String,
    pub host: String,
    pub remote_port: u16,
}

#[derive(Serialize, Deserialize, Clone, Default)]
pub struct Env {
    /// Never changes, so renaming an environment keeps its sealed values and its data.
    pub id: String,
    #[serde(default)]
    pub protected: bool,
    #[serde(default)]
    pub aws_profile: Option<String>,
    #[serde(default)]
    pub aws_region: Option<String>,
    #[serde(default)]
    pub services: BTreeMap<String, Place>,
    #[serde(default)]
    pub tunnels: BTreeMap<String, Tunnel>,
    #[serde(default)]
    pub vars: BTreeMap<String, BTreeMap<String, String>>,
    /// Command that fills the local database. Written once, replayed without an agent.
    #[serde(default)]
    pub seed: Option<Seed>,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct Seed {
    pub app: String,
    pub command: String,
    /// Written by a coding agent, so it runs without the user's own secrets.
    #[serde(default)]
    pub agent: bool,
}

impl Env {
    pub fn new() -> Result<Self> {
        Ok(Self { id: hex(&random::<5>()?), ..Default::default() })
    }
    fn place(&self, app: &str, name: &str) -> String {
        format!("{}/{app}/{name}", self.id)
    }
    pub fn set(&mut self, vault: &Vault, app: &str, name: &str, value: &str) -> Result<()> {
        check_variable(name)?;
        let sealed = vault.seal(value, &self.place(app, name))?;
        self.vars.entry(app.into()).or_default().insert(name.into(), sealed);
        Ok(())
    }
    /// The values one app gets: those for every app, then its own on top.
    pub fn values(&self, vault: &Vault, app: &str) -> Result<BTreeMap<String, String>> {
        let mut out = self.own_values(vault, ALL_APPS)?;
        out.extend(self.own_values(vault, app)?);
        Ok(out)
    }
    /// Only what was saved for exactly this app.
    pub fn own_values(&self, vault: &Vault, app: &str) -> Result<BTreeMap<String, String>> {
        self.vars.get(app).into_iter().flatten().map(|(name, sealed)| Ok((name.clone(), vault.unseal(sealed, &self.place(app, name)).with_context(|| name.clone())?))).collect()
    }
    pub fn names(&self, app: &str) -> Vec<String> {
        let mut names: Vec<String> = [ALL_APPS, app].iter().filter_map(|g| self.vars.get(*g)).flat_map(|v| v.keys().cloned()).collect();
        names.sort();
        names.dedup();
        names
    }
}

pub fn check_name(kind: &str, name: &str) -> Result<()> {
    let fine = !name.is_empty() && name.len() <= 40 && name.starts_with(|c: char| c.is_ascii_alphanumeric()) && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    if !fine {
        bail!("{kind} name \"{name}\": use lowercase letters, digits and dashes, 40 at most");
    }
    Ok(())
}

/// Values travel to Docker through the environment of the docker command, so names that would change that command
/// itself are refused.
pub fn check_variable(name: &str) -> Result<()> {
    if name.is_empty() || name.starts_with(|c: char| c.is_ascii_digit()) || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        bail!("\"{name}\" is not a variable name");
    }
    let upper = name.to_uppercase();
    if ["PATH", "HOME", "USERPROFILE", "SYSTEMROOT"].contains(&upper.as_str()) || ["DOCKER_", "LD_", "DYLD_", "COMPOSE_"].iter().any(|p| upper.starts_with(p)) {
        bail!("{name} can't be set here: it would change Docker itself");
    }
    Ok(())
}

pub fn slug(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    out.truncate(40);
    out.trim_end_matches('-').to_string()
}

pub fn data_dir() -> Result<PathBuf> {
    match std::env::var_os("FORGE_HOME") {
        Some(dir) => Ok(dir.into()),
        None => {
            let base = dirs::data_local_dir().context("this system has no data folder")?;
            // On Windows the program itself is installed in a folder called Forge there.
            Ok(if cfg!(windows) { base.join("app.forge.desktop").join("engine") } else { base.join("forge") })
        }
    }
}

pub fn write_private(path: &Path, bytes: &[u8]) -> Result<()> {
    let temporary = path.with_extension(format!("tmp{}", std::process::id()));
    let mut options = OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(&temporary)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    std::fs::rename(&temporary, path)?;
    Ok(())
}

pub struct Store {
    pub dir: PathBuf,
    pub state: State,
    pub vault: Vault,
}

impl Store {
    pub fn open() -> Result<Self> {
        let dir = data_dir()?;
        std::fs::create_dir_all(&dir)?;
        #[cfg(unix)]
        std::fs::set_permissions(&dir, std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
        let _lock = lock(&dir)?;
        let state = read(&dir)?;
        let has_values = state.projects.values().any(|p| p.envs.values().any(|e| e.vars.values().any(|v| !v.is_empty())));
        let vault = Vault::open(&dir, has_values)?;
        Ok(Self { dir, state, vault })
    }

    /// Reads the newest state, changes it and saves it under a lock, so two Forge commands never undo each other.
    pub fn change<T>(&mut self, edit: impl FnOnce(&mut State, &Vault) -> Result<T>) -> Result<T> {
        let _lock = lock(&self.dir)?;
        let mut state = read(&self.dir)?;
        let result = edit(&mut state, &self.vault)?;
        write_private(&self.dir.join("state.json"), &serde_json::to_vec_pretty(&state)?)?;
        self.state = state;
        Ok(result)
    }

    pub fn project(&self, name: &str) -> Result<&Project> {
        self.state.projects.get(name).with_context(|| format!("no project \"{name}\". Known: {}", list(self.state.projects.keys())))
    }

    pub fn docker(&self, project: &str) -> Result<Docker> {
        Ok(Docker::named(&self.project(project)?.place))
    }

    /// Every Docker that has projects.
    pub fn dockers(&self) -> Vec<Docker> {
        self.state.projects.values().map(|p| Docker::named(&p.place)).collect::<BTreeSet<_>>().into_iter().collect()
    }

    pub fn env(&self, project: &str, env: &str) -> Result<&Env> {
        let p = self.project(project)?;
        p.envs.get(env).with_context(|| format!("{project} has no environment \"{env}\". Known: {}", list(p.envs.keys())))
    }

    /// An empty file, laid over a repository's own `.env` files inside the containers.
    pub fn empty_file(&self) -> Result<PathBuf> {
        let path = self.dir.join("empty");
        if std::fs::metadata(&path).map(|m| m.len() != 0).unwrap_or(true) {
            File::create(&path)?;
        }
        Ok(path)
    }
}

impl Project {
    /// An app the way it runs now.
    pub fn app_now(&self, name: &str) -> Option<App> {
        let mut app = self.apps.get(name)?.clone();
        if let Some(port) = self.now.ports.get(name) {
            (app.port, app.fixed_port) = (*port, true);
        }
        Some(app)
    }
}

impl State {
    pub fn env_mut(&mut self, project: &str, env: &str) -> Result<&mut Env> {
        let p = self.projects.get_mut(project).with_context(|| format!("no project \"{project}\""))?;
        p.envs.get_mut(env).with_context(|| format!("{project} has no environment \"{env}\""))
    }
}

pub fn list<'a>(names: impl Iterator<Item = &'a String>) -> String {
    let all: Vec<&str> = names.map(String::as_str).collect();
    if all.is_empty() { "none yet".into() } else { all.join(", ") }
}

fn lock(dir: &Path) -> Result<File> {
    let file = OpenOptions::new().create(true).truncate(false).write(true).open(dir.join("lock"))?;
    file.lock()?;
    Ok(file)
}

/// Held while a project starts or stops, so two commands never build the same project at once.
pub fn lock_named(dir: &Path, project: &str) -> Result<File> {
    let file = OpenOptions::new().create(true).truncate(false).write(true).open(dir.join(format!("busy-{project}.lock")))?;
    if file.try_lock().is_err() {
        bail!("{project} is already starting or stopping");
    }
    Ok(file)
}

fn read(dir: &Path) -> Result<State> {
    match std::fs::read(dir.join("state.json")) {
        Ok(bytes) => serde_json::from_slice(&bytes).context("state.json is damaged"),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(State::default()),
        Err(e) => Err(e.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_that_would_steer_docker_are_refused() {
        for bad in ["PATH", "DOCKER_HOST", "LD_PRELOAD", "1A", "A-B", ""] {
            assert!(check_variable(bad).is_err(), "{bad}");
        }
        assert!(check_variable("POSTGRES_DB_HOST").is_ok());
    }

    #[test]
    fn slugs_are_valid_names() {
        assert_eq!(slug("Acme API (v2)"), "acme-api-v2");
        assert!(check_name("project", &slug("Acme API (v2)")).is_ok());
        assert!(check_name("project", "-x").is_err());
    }
}
