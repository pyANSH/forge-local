//! Variables in and out of `.env` files: importing, with a word about every value that differs from the saved one,
//! exporting, and moving a project's own `.env` files into the vault and back. Values come out only for a person.

use crate::docker::{Call, Docker, wsl_path};
use crate::import::{apps_of, env_files, looks_live};
use crate::model::{ALL_APPS, Env, Project, Store, Vaulted, check_variable, list, write_after};
use crate::envfile;
use anyhow::{Context, Result, bail};
use serde::Serialize;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// Which of the values that differ from the saved ones are replaced.
#[derive(Clone, Debug, PartialEq)]
pub enum Replace {
    All,
    None,
    /// By name, or for moving files by `environment/app/NAME`.
    Only(BTreeSet<String>),
    /// Nobody said: refused when something differs.
    Unsaid,
}

impl Replace {
    /// `"all"`, `"none"`, a list, or nothing.
    pub fn from_json(v: &Value) -> Result<Self> {
        Ok(match v {
            Value::Null => Self::Unsaid,
            Value::String(s) if s == "all" => Self::All,
            Value::String(s) if s == "none" => Self::None,
            Value::Array(names) => Self::Only(names.iter().filter_map(|n| n.as_str().map(String::from)).collect()),
            _ => bail!("replace: \"all\", \"none\" or a list of names"),
        })
    }
    pub fn takes(&self, id: &str) -> bool {
        match self {
            Self::All => true,
            Self::Only(ids) => ids.contains(id),
            Self::None | Self::Unsaid => false,
        }
    }
    /// `what` they have: see `already`.
    fn check(&self, conflicts: &[String], what: &str) -> Result<()> {
        if *self == Self::Unsaid && !conflicts.is_empty() {
            let have = if conflicts.len() == 1 { "has" } else { "have" };
            bail!("{} {have} {what} already. Say which to replace, or keep them all", list(conflicts.iter()));
        }
        Ok(())
    }
}

/// What a text would change. Names only, never values.
#[derive(Serialize, Default, Debug, PartialEq)]
pub struct Look {
    pub new: Vec<String>,
    /// Saved with the same value already: left as they are.
    pub same: Vec<String>,
    /// Saved with another value.
    pub conflicts: Vec<String>,
    /// Not variable names Forge takes.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub refused: Vec<String>,
}

impl Look {
    /// Every saved name in one list. Which of them have the same value would say whether a guess is right.
    fn blind(mut self) -> Self {
        self.conflicts.append(&mut self.same);
        self.conflicts.sort();
        self
    }
}

/// A command can be an agent's, so about a protected environment it hears only which names are saved.
fn is_blind(store: &Store, project: &str, env: &str, by_command: bool) -> bool {
    by_command && store.env(project, env).is_ok_and(|e| e.protected)
}

/// What the names that are asked about have in an environment.
pub fn already(store: &Store, project: &str, env: &str, by_command: bool) -> String {
    format!("{} value in {env}", if is_blind(store, project, env, by_command) { "a" } else { "another" })
}

pub fn compare(saved: &BTreeMap<String, String>, values: &BTreeMap<String, String>) -> Look {
    let mut look = Look::default();
    for (name, value) in values {
        let to = match saved.get(name) {
            _ if check_variable(name).is_err() => &mut look.refused,
            None => &mut look.new,
            Some(v) if v == value => &mut look.same,
            Some(_) => &mut look.conflicts,
        };
        to.push(name.clone());
    }
    look
}

fn check_app(store: &Store, project: &str, app: &str) -> Result<()> {
    let p = store.project(project)?;
    if app != ALL_APPS && !p.apps.contains_key(app) {
        bail!("{project} has no app \"{app}\". Known: {}", list(p.apps.keys()));
    }
    Ok(())
}

/// What the app gets now: the values for every app, then its own. Nothing when the environment is new.
fn saved(store: &Store, project: &str, env: &str, app: &str) -> Result<BTreeMap<String, String>> {
    match store.project(project)?.envs.get(env) {
        Some(e) => e.values(&store.vault, app),
        None => Ok(BTreeMap::new()),
    }
}

/// `by_command`: the command line asks, and not the window or a paired device.
pub fn import_look(store: &Store, project: &str, env: &str, app: &str, text: &str, by_command: bool) -> Result<Look> {
    check_app(store, project, app)?;
    let look = compare(&saved(store, project, env, app)?, &envfile::parse(text));
    Ok(if is_blind(store, project, env, by_command) { look.blind() } else { look })
}

/// Saves the new values of a text, and those that differ when `replace` says so. Says what it did.
pub fn import(store: &mut Store, project: &str, env: &str, app: &str, text: &str, replace: &Replace, by_command: bool) -> Result<String> {
    let values = envfile::parse(text);
    let look = import_look(store, project, env, app, text, by_command)?;
    replace.check(&look.conflicts, &already(store, project, env, by_command))?;
    let (taken, kept): (Vec<&String>, Vec<&String>) = look.conflicts.iter().partition(|n| replace.takes(n));
    let saving: Vec<&String> = look.new.iter().chain(taken).collect();
    store.change(|state, vault| {
        let e = state.env_mut(project, env)?;
        saving.iter().try_for_each(|name| e.set(vault, app, name, &values[*name]))
    })?;
    let mut said = format!("{} values saved", saving.len());
    for (names, words) in [(kept.len(), "kept as they were"), (look.same.len(), "the same already")] {
        if names > 0 {
            said.push_str(&format!(", {names} {words}"));
        }
    }
    if !look.refused.is_empty() {
        said.push_str(&format!(", skipped {}", look.refused.join(" ")));
    }
    Ok(said)
}

/// `.env` text of what an app gets, or of the values for every app, and how many values. For a person only: callers
/// ask for the typed name of a protected environment.
pub fn export(store: &Store, project: &str, env: &str, app: &str) -> Result<(String, usize)> {
    check_app(store, project, app)?;
    let values = store.env(project, env)?.values(&store.vault, app)?;
    Ok((envfile::text(&values)?, values.len()))
}

/// Writes values to a file that only its owner can read. Says so when that isn't true: not every drive can do that.
pub fn write(path: &Path, text: &str) -> Result<bool> {
    if let Some(folder) = path.parent().filter(|f| !f.as_os_str().is_empty()) {
        std::fs::create_dir_all(folder).with_context(|| folder.display().to_string())?;
    }
    match wsl_path(path).filter(|_| cfg!(windows)) {
        // Windows can't say who may read a file in there, so Linux writes it.
        Some((distribution, inside)) => write_as_linux(&Docker::Wsl(distribution), &inside, text),
        None => {
            let mut private = false;
            write_after(path, text.as_bytes(), |new| private = only_ours(new)).map(|_| private)
        }
    }
    .with_context(|| path.display().to_string())
}

#[cfg(unix)]
fn only_ours(new: &Path) -> bool {
    // It was made that way. A drive of Windows, or a stick, says otherwise.
    std::fs::metadata(new).is_ok_and(|m| std::os::unix::fs::PermissionsExt::mode(&m.permissions()) & 0o077 == 0)
}

/// Takes away what the folder allows others. Windows itself keeps its access.
#[cfg(windows)]
fn only_ours(new: &Path) -> bool {
    let said = |program: &str, args: &[&str]| {
        let mut command = crate::docker::command(program);
        if program == "icacls" {
            command.arg(new);
        }
        command.args(args).output().ok().filter(|o| o.status.success()).map(|o| String::from_utf8_lossy(&o.stdout).to_string())
    };
    // "computer\name","S-1-5-21-…"
    let me = said("whoami", &["/user", "/fo", "csv", "/nh"]).and_then(|line| line.rsplit('"').nth(1).filter(|id| id.starts_with("S-1-")).map(|id| format!("*{id}:F")));
    let Some(me) = me else { return false };
    // A drive that knows no such rights may say yes to this all the same, so it is looked at afterwards.
    said("icacls", &["/inheritance:r", "/grant:r", &me, "*S-1-5-18:F"]).is_some() && said("icacls", &[]).is_some_and(|rights| rights.matches(":(").count() == 2 && !rights.contains("(I)"))
}

fn write_as_linux(d: &Docker, path: &str, text: &str) -> Result<bool> {
    let script = r#"umask 077; [ -d "$1" ] && { echo "it is a folder" >&2; exit 1; }
new=$(mktemp "$1.XXXXXX") || exit 1
cat > "$new" && { sync "$new" || true; } && mv -f "$new" "$1" || { rm -f "$new"; exit 1; }
stat -c %a "$1" || true"#;
    let out = d.output("sh", &["-c", script, "sh", path], &Call { stdin: Some(text.as_bytes()), ..Default::default() })?;
    if !out.status.success() {
        bail!("{}", String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim() == "600")
}

/// What to add when others can read it.
pub fn readable(private: bool) -> &'static str {
    if private { "" } else { ". Others on this computer may be able to read it there" }
}

// ---- moving the project's own files into the vault ----

#[derive(Serialize, Debug)]
pub struct File {
    pub path: String,
    pub env: String,
    /// Or `*` for every app.
    pub apps: Vec<String>,
    /// The environment comes with it.
    pub new_env: bool,
    /// Another file of this name was moved before; this one takes its place, and that one is gone.
    pub before: bool,
    #[serde(skip)]
    text: String,
}

#[derive(Serialize, Debug)]
pub struct Conflict {
    /// `environment/app/NAME`, for `replace`.
    pub id: String,
    pub env: String,
    pub app: String,
    pub name: String,
}

impl Conflict {
    pub fn words(&self) -> String {
        format!("{} in {}{}", self.name, self.env, if self.app == ALL_APPS { String::new() } else { format!(", {}", self.app) })
    }
}

#[derive(Serialize, Debug)]
pub struct VaultLook {
    pub files: Vec<File>,
    /// Files that git tracks: they are refused.
    pub tracked: Vec<String>,
    pub new: usize,
    pub same: usize,
    pub conflicts: Vec<Conflict>,
    pub refused: Vec<String>,
    #[serde(skip)]
    values: BTreeMap<(String, String), BTreeMap<String, String>>,
}

/// The `.env` files that importing a project reads, and what moving them would change. `only`: one environment.
/// `by_command`: as for `import_look`.
pub fn vault_look(store: &Store, project: &str, only: Option<&str>, by_command: bool) -> Result<VaultLook> {
    let p = store.project(project)?;
    let dirs: BTreeSet<String> = p.apps.values().map(|a| a.dir.clone()).collect();
    let mut files = Vec::new();
    // Later files of one environment win, as they do when a project is imported.
    let mut values: BTreeMap<(String, String), BTreeMap<String, String>> = BTreeMap::new();
    for f in env_files(&p.root, &dirs).into_iter().filter(|f| only.is_none_or(|o| o == f.env)) {
        let bytes = std::fs::read(p.root.join(&f.path)).with_context(|| f.path.clone())?;
        let text = String::from_utf8(bytes).with_context(|| format!("{} isn't text", f.path))?;
        let apps = apps_of(p, &f.dir);
        for app in &apps {
            values.entry((f.env.clone(), app.clone())).or_default().extend(envfile::parse(&text));
        }
        let same = |v: &Vaulted| !is_blind(store, project, &f.env, by_command) && store.vault.unseal(&v.sealed, &Vaulted::place(project, &f.path)).is_ok_and(|t| t == text);
        let before = p.vaulted.get(&f.path).is_some_and(|v| !same(v));
        files.push(File { new_env: !p.envs.contains_key(&f.env), before, path: f.path, env: f.env, apps, text });
    }
    if let Some(env) = only.filter(|_| files.is_empty()) {
        store.env(project, env)?;
    }
    let (mut new, mut same, mut conflicts, mut refused) = (0, 0, Vec::new(), BTreeSet::new());
    for ((env, app), values) in &values {
        let look = compare(&saved(store, project, env, app)?, values);
        let look = if is_blind(store, project, env, by_command) { look.blind() } else { look };
        (new, same) = (new + look.new.len(), same + look.same.len());
        refused.extend(look.refused);
        conflicts.extend(look.conflicts.into_iter().map(|name| Conflict { id: format!("{env}/{app}/{name}"), env: env.clone(), app: app.clone(), name }));
    }
    Ok(VaultLook { tracked: tracked(store, project, &files)?, files, new, same, conflicts, refused: refused.into_iter().collect(), values })
}

/// The files of these that git tracks; outside a repository, none. Each folder is asked about for itself, because it can
/// be a repository of its own.
fn tracked(store: &Store, project: &str, files: &[File]) -> Result<Vec<String>> {
    let (d, root) = (store.docker(project)?, &store.project(project)?.root);
    let mut folders: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for f in files {
        let (folder, name) = f.path.rsplit_once('/').unwrap_or(("", &f.path));
        folders.entry(folder).or_default().push(name);
    }
    let mut out = Vec::new();
    for (folder, names) in folders {
        let place = if folder.is_empty() { root.clone() } else { root.join(folder) };
        let at = d.path(&place)?;
        let args: Vec<&str> = ["-C", &at, "ls-files", "-z", "--"].into_iter().chain(names.iter().copied()).collect();
        let why = match d.output("git", &args, &Call::default()) {
            Ok(said) if said.status.success() => {
                out.extend(String::from_utf8_lossy(&said.stdout).split('\0').filter(|n| !n.is_empty()).map(|n| if folder.is_empty() { n.to_string() } else { format!("{folder}/{n}") }));
                continue;
            }
            Ok(said) => String::from_utf8_lossy(&said.stderr).lines().next().unwrap_or("no reason given").to_string(),
            Err(error) => format!("{error:#}"),
        };
        // Without git, or where git won't look, only a place without any repository is sure to have none.
        if std::fs::canonicalize(&place).unwrap_or(place).ancestors().any(|a| a.join(".git").exists()) {
            bail!("git couldn't be asked whether {} is in it, so nothing was moved: {why}", list(names.iter().map(|n| n.to_string()).collect::<Vec<_>>().iter()));
        }
    }
    Ok(out)
}

pub fn tracked_refusal(tracked: &[String]) -> Result<()> {
    if !tracked.is_empty() {
        let (them, are) = if tracked.len() == 1 { ("it", "is") } else { ("them", "are") };
        bail!("{} {are} in git, so {them} {are} in its history anyway, and moving {them} wouldn't take the values out of there. Take {them} out of git first (git rm --cached {}), and change the values that matter", list(tracked.iter()), tracked.join(" "));
    }
    Ok(())
}

/// Seals the values of the project's `.env` files into their environments, keeps each file as it was, sealed, and then
/// deletes it from the folder. Says what it did. `by_command`: as for `import_look`.
pub fn vault(store: &mut Store, project: &str, only: Option<&str>, replace: &Replace, by_command: bool) -> Result<Vec<String>> {
    let look = vault_look(store, project, only, by_command)?;
    let root = store.project(project)?.root.clone();
    if look.files.is_empty() {
        bail!("there is no .env file in {}", root.display());
    }
    tracked_refusal(&look.tracked)?;
    let ids: Vec<String> = look.conflicts.iter().map(|c| c.id.clone()).collect();
    replace.check(&ids, "another value in Forge")?;
    // Of those, the ones in a protected environment may well be the same. They count as replaced, like the others.
    let blind: BTreeSet<&String> = look.conflicts.iter().filter(|c| is_blind(store, project, &c.env, by_command)).map(|c| &c.id).collect();
    let kept = ids.iter().filter(|id| !replace.takes(id)).count();
    let saved = store.change(|state, vault| {
        let p = state.projects.get_mut(project).context("project")?;
        for (env, _) in look.values.keys() {
            if !p.envs.contains_key(env) {
                p.envs.insert(env.clone(), Env { protected: looks_live(env), ..Env::new()? });
            }
        }
        // What each app got before any of this: writing a value for every app changes what an app without its own gets.
        let before = look.values.keys().map(|(env, app)| p.envs.get(env).context("environment")?.values(vault, app)).collect::<Result<Vec<_>>>()?;
        let mut saved = 0;
        for (((env, app), values), before) in look.values.iter().zip(&before) {
            let e = p.envs.get_mut(env).context("environment")?;
            // The values for every app are written by now: they come first.
            let now = e.values(vault, app)?;
            for (name, value) in values.iter().filter(|(n, _)| check_variable(n).is_ok()) {
                let id = format!("{env}/{app}/{name}");
                let kept = before.get(name).filter(|v| *v != value && !replace.takes(&id));
                let wanted = kept.unwrap_or(value);
                let differs = now.get(name) != Some(wanted);
                if differs {
                    e.set(vault, app, name, wanted)?;
                }
                saved += usize::from(differs || (blind.contains(&id) && replace.takes(&id)));
            }
        }
        for f in &look.files {
            let sealed = vault.seal(&f.text, &Vaulted::place(project, &f.path))?;
            p.vaulted.insert(f.path.clone(), Vaulted { sealed, env: p.envs.get(&f.env).map(|e| e.id.clone()), apps: f.apps.clone() });
        }
        Ok(saved)
    })?;
    // Only now that they are kept.
    let mut said = Vec::new();
    for f in &look.files {
        match take_away(&root.join(&f.path), &f.text) {
            Ok(false) => said.push(format!("{} changed meanwhile and was left; move it again", f.path)),
            Ok(true) => said.push(format!("{} is in the vault: {}", f.path, f.env)),
            Err(e) => said.push(format!("{} couldn't be deleted ({e}). Its values are in the vault; delete it yourself", f.path)),
        }
    }
    let same = if look.same > 0 { format!(", {} the same already", look.same) } else { String::new() };
    let skipped = if look.refused.is_empty() { String::new() } else { format!(", skipped {}", look.refused.join(" ")) };
    said.push(format!("{saved} values saved{same}{}{skipped}", if kept > 0 { format!(", {kept} kept as they were") } else { String::new() }));
    for env in look.files.iter().filter(|f| f.new_env && looks_live(&f.env)).map(|f| &f.env).collect::<BTreeSet<_>>() {
        said.push(format!("{env} is protected: it starts only when you type its name"));
    }
    Ok(said)
}

/// Deletes a file that is sealed with this text. One that was saved again since it was read stays.
fn take_away(path: &Path, text: &str) -> std::io::Result<bool> {
    let same = std::fs::read(path)? == text.as_bytes();
    if same {
        std::fs::remove_file(path)?;
    }
    Ok(same)
}

// ---- and back ----

#[derive(Serialize, Debug)]
pub struct Stored {
    pub path: String,
    /// Its environment now, when it has one.
    pub env: Option<String>,
    /// That one is protected, so its name is typed before the values come out.
    pub protected: bool,
    /// A file is at its place in the folder now.
    pub there: bool,
    /// With just what would be written.
    pub same: bool,
}

/// The environment a stored file belongs to now, whatever its name was then.
pub fn env_of<'a>(p: &'a Project, file: &Vaulted) -> Option<(&'a String, &'a Env)> {
    p.envs.iter().find(|(_, e)| file.env.as_ref() == Some(&e.id))
}

/// Whether something is at this place, and whether it is just this text. What can't be read counts as something else.
fn found(path: &Path, text: Option<&str>) -> (bool, bool) {
    match std::fs::read(path) {
        Ok(now) => (true, text.is_some_and(|t| t.as_bytes() == now)),
        Err(e) => (e.kind() != std::io::ErrorKind::NotFound, false),
    }
}

/// The text a stored file would be written back with: as it was, or with the values Forge has now.
fn text_of(store: &Store, project: &str, path: &str, file: &Vaulted, current: bool) -> Result<String> {
    if !current {
        return store.vault.unseal(&file.sealed, &Vaulted::place(project, path));
    }
    let p = store.project(project)?;
    let env = env_of(p, file).map(|(n, _)| n).with_context(|| format!("{path} has no environment in Forge"))?;
    Ok(export(store, project, env, file.apps.first().map_or(ALL_APPS, String::as_str))?.0)
}

/// `by_command`: as for `import_look`.
pub fn revert_look(store: &Store, project: &str, current: bool, by_command: bool) -> Result<Vec<Stored>> {
    let p = store.project(project)?;
    p.vaulted
        .iter()
        .map(|(path, file)| {
            let env = env_of(p, file);
            let protected = env.is_some_and(|(_, e)| e.protected);
            let (there, same) = found(&p.root.join(path), text_of(store, project, path, file, current).ok().as_deref());
            Ok(Stored { path: path.clone(), env: env.map(|(n, _)| n.clone()), protected, there, same: same && !(by_command && protected) })
        })
        .collect()
}

/// The stored files that are meant: these, or all. An error when there is none.
pub fn stored(store: &Store, project: &str, files: &[String]) -> Result<Vec<(String, Vaulted)>> {
    let p = store.project(project)?;
    let wanted: Vec<String> = files.iter().map(|f| f.trim_start_matches("./").replace('\\', "/")).collect();
    if let Some(missing) = wanted.iter().find(|w| !p.vaulted.contains_key(*w)) {
        bail!("{missing} isn't in the vault as a file. In it: {}", list(p.vaulted.keys()));
    }
    if p.vaulted.is_empty() {
        bail!("no .env file of {project} is in the vault");
    }
    Ok(p.vaulted.iter().filter(|(path, _)| wanted.is_empty() || wanted.contains(path)).map(|(path, f)| (path.clone(), f.clone())).collect())
}

/// Writes stored files back to the folder, all or these, and forgets them. A file that is there with other content is
/// replaced only with `force`.
pub fn revert(store: &mut Store, project: &str, files: &[String], force: bool, current: bool) -> Result<Vec<String>> {
    let chosen = stored(store, project, files)?;
    let root = store.project(project)?.root.clone();
    let mut texts = Vec::new();
    let mut differ = Vec::new();
    for (path, file) in &chosen {
        let text = text_of(store, project, path, file, current)?;
        if found(&root.join(path), Some(&text)) == (true, false) {
            differ.push(path.clone());
        }
        texts.push((path.clone(), text));
    }
    if !differ.is_empty() && !force {
        let (is, it) = if differ.len() == 1 { ("is", "it") } else { ("are", "them") };
        bail!("{} {is} there already, with other content. Replace {it}, or move {it} away first", list(differ.iter()));
    }
    let mut said = Vec::new();
    for (path, text) in &texts {
        let private = write(&root.join(path), text)?;
        said.push(format!("{path} is back{}{}", if current { ", with the values Forge has now" } else { "" }, readable(private)));
    }
    store.change(|state, _| {
        let p = state.projects.get_mut(project).context("project")?;
        texts.iter().for_each(|(path, _)| { p.vaulted.remove(path); });
        Ok(())
    })?;
    Ok(said)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "linux")]
    #[test]
    fn values_are_written_for_their_owner_only() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("forge-write-test-{}", std::process::id()));
        let mode = |file: &str| std::fs::metadata(dir.join(file)).unwrap().permissions().mode() & 0o777;
        assert!(write(&dir.join("new/.env"), "A=1\n").unwrap());
        // As from Windows into a distribution, here with this computer's own shell. A file that others could read is replaced.
        let odd = dir.join("it's $HOME/.env out");
        std::fs::create_dir_all(odd.parent().unwrap()).unwrap();
        std::fs::write(&odd, "old").unwrap();
        std::fs::set_permissions(&odd, PermissionsExt::from_mode(0o644)).unwrap();
        assert!(write_as_linux(&Docker::Here, odd.to_str().unwrap(), "A='x y'\n").unwrap());
        assert_eq!((mode("new/.env"), mode("it's $HOME/.env out"), std::fs::read_to_string(&odd).unwrap().as_str()), (0o600, 0o600, "A='x y'\n"));
        assert_eq!(std::fs::read_dir(odd.parent().unwrap()).unwrap().count(), 1);
        for bad in [dir.join("new"), dir.join("nowhere/.env")] {
            assert!(write_as_linux(&Docker::Here, bad.to_str().unwrap(), "A=1").is_err());
        }
        assert!(format!("{:#}", write(&dir.join("new"), "A=1").unwrap_err()).contains("it is a folder"));
        assert_eq!((std::fs::read_dir(dir.join("new")).unwrap().count(), std::fs::read_dir(&dir).unwrap().count()), (1, 2));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn values_that_differ_are_conflicts_and_equal_ones_are_left() {
        let saved: BTreeMap<String, String> = [("A", "1"), ("B", "2"), ("C", "3")].map(|(k, v)| (k.into(), v.into())).into();
        let text = envfile::parse("A=1\nB=two\nD=4\nPATH=/x\n");
        let look = compare(&saved, &text);
        assert_eq!(look, Look { new: vec!["D".into()], same: vec!["A".into()], conflicts: vec!["B".into()], refused: vec!["PATH".into()] });
        let replace = Replace::from_json(&serde_json::json!(["B"])).unwrap();
        assert!(replace.takes("B") && !replace.takes("A"));
        assert_eq!(Replace::from_json(&Value::Null).unwrap(), Replace::Unsaid);
        assert!(Replace::Unsaid.check(&["B".into()], "another value in dev").unwrap_err().to_string().contains("B has another value in dev already"));
        assert!(Replace::None.check(&["B".into()], "dev").is_ok() && Replace::Unsaid.check(&[], "dev").is_ok());
        assert!(Replace::from_json(&serde_json::json!(3)).is_err());
        assert_eq!(look.blind(), Look { new: vec!["D".into()], same: vec![], conflicts: vec!["A".into(), "B".into()], refused: vec!["PATH".into()] });
    }

    /// A Forge and a project "shop" in one new folder: "web" and "api" have their own folders.
    fn shop(name: &str) -> (std::path::PathBuf, Store) {
        let dir = std::env::temp_dir().join(format!("forge-dotenv-test-{name}-{}", std::process::id()));
        let app = |of: &str| serde_json::json!({"dir": of, "run": "npm start", "image": "node:24"});
        let state = serde_json::json!({"projects": {"shop": {"root": dir.join("shop"), "apps": {"web": app("web"), "api": app("api")}, "envs": {"live": {"id": "aa", "protected": true}}}}});
        ["web", "api"].iter().for_each(|a| std::fs::create_dir_all(dir.join("shop").join(a)).unwrap());
        std::fs::write(dir.join("state.json"), state.to_string()).unwrap();
        let store = Store { dir: dir.clone(), state: serde_json::from_value(state).unwrap(), vault: crate::vault::Vault::with_key(&"07".repeat(32)).unwrap() };
        (dir, store)
    }

    #[test]
    fn an_app_keeps_its_own_value_beside_one_for_every_app() {
        let (dir, mut s) = shop("own");
        let write = |file: &str, text: &str| std::fs::write(dir.join("shop").join(file), text).unwrap();
        let gets = |s: &Store, app: &str| s.env("shop", "dev").unwrap().values(&s.vault, app).unwrap();
        write(".env", "URL=root\nSAME=1\n");
        write("web/.env", "URL=web\nSAME=1\n");
        let said = vault(&mut s, "shop", None, &Replace::Unsaid, false).unwrap();
        assert!(said.last().unwrap().starts_with("3 values saved"), "{said:?}");
        assert_eq!((gets(&s, "web")["URL"].as_str(), gets(&s, "api")["URL"].as_str(), gets(&s, "web")["SAME"].as_str()), ("web", "root", "1"));

        // Both differ from what is saved, and only the one for every app is replaced: the web's stays as it was.
        write(".env", "SAME=2\n");
        write("web/.env", "SAME=3\n");
        vault(&mut s, "shop", None, &Replace::Only(["dev/*/SAME".to_string()].into()), false).unwrap();
        assert_eq!((gets(&s, "web")["SAME"].as_str(), gets(&s, "api")["SAME"].as_str()), ("1", "2"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_folder_with_a_repository_of_its_own_is_asked_for_itself() {
        let (dir, s) = shop("nested");
        let web = dir.join("shop/web");
        std::fs::write(web.join(".env"), "A=1\n").unwrap();
        std::fs::write(dir.join("shop/.env"), "A=1\n").unwrap();
        let git = |args: &[&str]| std::process::Command::new("git").arg("-C").arg(&web).args(args).output().is_ok_and(|o| o.status.success());
        if git(&["init", "-q"]) && git(&["add", ".env"]) {
            assert_eq!(vault_look(&s, "shop", None, false).unwrap().tracked, ["web/.env"]);
        }
        // A repository that git can't read says nothing about what is in it.
        std::fs::remove_dir_all(web.join(".git")).ok();
        std::fs::write(web.join(".git"), "gitdir: /nowhere/at/all").unwrap();
        assert!(vault_look(&s, "shop", None, false).unwrap_err().to_string().contains("git couldn't be asked whether .env is in it"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn only_what_is_sealed_is_deleted_and_only_what_is_known_is_replaced() {
        let (dir, mut s) = shop("files");
        let file = dir.join("shop/.env");
        std::fs::write(&file, "A=2\n").unwrap();
        assert!(!take_away(&file, "A=1\n").unwrap() && file.exists());
        assert!(take_away(&file, "A=2\n").unwrap() && !file.exists());
        assert_eq!(found(&file, Some("A=2\n")), (false, false));

        // Moved a second time: it says so when that loses the first one.
        std::fs::write(&file, "A=1\n").unwrap();
        vault(&mut s, "shop", None, &Replace::None, false).unwrap();
        std::fs::write(&file, "A=1\n").unwrap();
        assert!(!vault_look(&s, "shop", None, false).unwrap().files[0].before);
        std::fs::write(&file, "A=2\n").unwrap();
        assert!(vault_look(&s, "shop", None, false).unwrap().files[0].before);

        // Something that can't be read is there all the same.
        std::fs::remove_file(&file).unwrap();
        std::fs::create_dir(&file).unwrap();
        let look = revert_look(&s, "shop", false, false).unwrap();
        assert!(look[0].there && !look[0].same);
        assert!(revert(&mut s, "shop", &[], false, false).unwrap_err().to_string().contains("there already"));
        assert!(format!("{:#}", revert(&mut s, "shop", &[], true, false).unwrap_err()).contains("it is a folder"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_command_does_not_hear_whether_a_guess_is_right() {
        let (dir, mut s) = shop("guess");
        s.change(|state, vault| state.env_mut("shop", "live")?.set(vault, ALL_APPS, "KEY", "right")).unwrap();
        std::fs::write(dir.join("shop/web/.env.live"), "KEY=right\n").unwrap();
        let looks = |s: &Store, guess: &str| {
            std::fs::write(dir.join("shop/web/.env.live"), guess).unwrap();
            let look = vault_look(s, "shop", None, true).unwrap();
            let blind = import_look(s, "shop", "live", ALL_APPS, guess, true).unwrap();
            (blind, look.same, look.conflicts.len(), look.files[0].before)
        };
        assert_eq!(looks(&s, "KEY=right\n"), looks(&s, "KEY=wrong\n"));
        let mut answers = |guess: &str, replace: &Replace| import(&mut s, "shop", "live", ALL_APPS, guess, replace, true).map_err(|e| e.to_string());
        for replace in [Replace::None, Replace::Unsaid] {
            assert_eq!(answers("KEY=right", &replace), answers("KEY=wrong", &replace));
        }
        assert!(answers("KEY=wrong", &Replace::Unsaid).unwrap_err().contains("KEY has a value in live already"));
        // The window and paired devices are people.
        assert_eq!(import_look(&s, "shop", "live", ALL_APPS, "KEY=right", false).unwrap().same, ["KEY"]);
        // Moving a file says no more.
        let mut moved = |guess: &str, replace: &Replace| {
            s.change(|state, vault| { state.projects.get_mut("shop").unwrap().vaulted.clear(); state.env_mut("shop", "live")?.set(vault, ALL_APPS, "KEY", "right") }).unwrap();
            std::fs::remove_file(dir.join("shop/web/.env.live")).ok();
            std::fs::write(dir.join("shop/.env.live"), guess).unwrap();
            vault(&mut s, "shop", None, replace, true).unwrap().pop().unwrap()
        };
        for (replace, said) in [(Replace::None, "0 values saved, 1 kept as they were"), (Replace::All, "1 values saved")] {
            assert_eq!((moved("KEY=right", &replace), moved("KEY=wrong", &replace)), (said.to_string(), said.to_string()));
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
