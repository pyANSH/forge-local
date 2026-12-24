//! Brings projects in: from a folder with one or many of them, or from a git address. The variables in their `.env`
//! files become environments. Nothing is started.

use crate::docker::{Call, Docker, from_wsl};
use crate::model::{Env, Store, list, slug};
use crate::{api, detect, mcp, run};
use anyhow::{Context, Result, bail};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

#[derive(Serialize)]
pub struct Found {
    pub name: String,
    pub path: PathBuf,
    pub apps: Vec<String>,
    /// Its files of variables, relative to it.
    pub env_files: Vec<String>,
    /// The name it has in Forge already.
    pub known: Option<String>,
}

const MARKS: [&str; 9] = [".git", detect::RECIPE, "package.json", "pnpm-workspace.yaml", "docker-compose.yml", "compose.yaml", "requirements.txt", "pyproject.toml", "go.mod"];
const SKIP: [&str; 8] = ["node_modules", "vendor", "venv", "target", "dist", "build", "Library", "AppData"];

/// The projects in a folder: itself, or else those in it.
pub fn look_in(store: &Store, path: &Path) -> Result<Vec<Found>> {
    let path = &std::path::absolute(path)?;
    if !path.is_dir() {
        bail!("no folder {}", path.display());
    }
    let mut out = Vec::new();
    find(store, path, 0, &mut out)?;
    out.sort_by_key(|f| (f.known.is_some(), f.name.clone()));
    Ok(out)
}

fn find(store: &Store, dir: &Path, depth: usize, out: &mut Vec<Found>) -> Result<()> {
    if MARKS.iter().any(|m| dir.join(m).exists()) {
        let apps: BTreeMap<_, _> = match detect::project(dir) {
            Ok(found) => found.apps,
            Err(error) if depth == 0 => return Err(error),
            Err(_) => return Ok(()),
        };
        if !apps.is_empty() {
            let known = store.state.projects.iter().find(|(_, p)| p.root == dir).map(|(n, _)| n.clone());
            let env_files = env_files(dir, &apps.values().map(|a| a.dir.clone()).collect()).into_iter().map(|f| f.path).collect();
            out.push(Found { name: slug(&dir.file_name().unwrap_or_default().to_string_lossy()), path: dir.into(), apps: apps.into_keys().collect(), env_files, known });
            return Ok(());
        }
    }
    if depth >= 3 || out.len() >= 200 {
        return Ok(());
    }
    let mut folders: Vec<PathBuf> = std::fs::read_dir(dir).into_iter().flatten().flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir())).map(|e| e.path()).collect();
    folders.sort();
    for folder in folders {
        let name = folder.file_name().unwrap_or_default().to_string_lossy().to_string();
        if !name.starts_with('.') && !SKIP.contains(&name.as_str()) {
            find(store, &folder, depth + 1, out)?;
        }
    }
    Ok(())
}

pub struct EnvFile {
    /// Relative to the project.
    pub path: String,
    /// Relative folder of the app it is for; the project's own folder is ".".
    pub dir: String,
    pub env: String,
    /// Later ones win.
    pub rank: usize,
}

/// `.env` and what belongs to it are for development; `.env.staging` is an environment of its own.
pub fn env_files(root: &Path, dirs: &BTreeSet<String>) -> Vec<EnvFile> {
    let mut out = Vec::new();
    for dir in dirs.iter().cloned().chain([".".to_string()]).collect::<BTreeSet<_>>() {
        for e in std::fs::read_dir(root.join(&dir)).into_iter().flatten().flatten() {
            let file = e.file_name().to_string_lossy().to_string();
            if !e.file_type().is_ok_and(|t| t.is_file()) {
                continue;
            }
            if let Some((env, rank)) = env_of(&file) {
                out.push(EnvFile { path: if dir == "." { file } else { format!("{dir}/{file}") }, dir: dir.clone(), env, rank });
            }
        }
    }
    out.sort_by(|a, b| (&a.dir, &a.env, a.rank).cmp(&(&b.dir, &b.env, b.rank)));
    out
}

fn env_of(file: &str) -> Option<(String, usize)> {
    let rest = if file == ".env" { "" } else { file.strip_prefix(".env.")? };
    let (name, local) = match rest { "local" => ("", 1), _ => rest.strip_suffix(".local").map_or((rest, 0), |r| (r, 1)) };
    if ["example", "sample", "template", "test", "ci", "vault", "keys", "bak", "backup", "old", "dist", "defaults", "schema"].iter().any(|w| name.split(['.', '-', '_']).any(|part| part == *w)) {
        return None;
    }
    match name {
        "" => Some(("dev".into(), local)),
        "dev" | "development" => Some(("dev".into(), 2 + local)),
        _ => Some((slug(name), local)).filter(|(n, _)| !n.is_empty()),
    }
}

/// Names that belong to something real start only when a person types them.
pub fn looks_live(env: &str) -> bool {
    env.split('-').any(|w| ["prod", "production", "live", "main"].contains(&w))
}

pub struct Wish<'a> {
    pub name: Option<&'a str>,
    pub apps: &'a [String],
    /// Take the variables in its `.env` files over.
    pub env_files: bool,
}

/// Adds a project with an environment that runs everything locally, and those of its `.env` files. Says what it did.
pub fn import(store: &mut Store, path: &Path, wish: &Wish, say: run::Say) -> Result<(String, Vec<String>)> {
    say("looking at the folder");
    let (name, apps) = mcp::add_project(store, path, wish.name, wish.apps, false)?;
    let mut said = vec![format!("apps: {}", list(apps.iter()))];
    let p = store.project(&name)?.clone();
    if p.envs.is_empty() {
        mcp::add_env(store, &name, "local")?;
        said.push("local: everything on this computer".into());
    }
    if !wish.env_files {
        return Ok((name, said));
    }
    let dirs: BTreeSet<String> = p.apps.values().map(|a| a.dir.clone()).collect();
    // An environment that was there already is the user's own.
    let mut fresh = BTreeSet::new();
    for file in env_files(&p.root, &dirs) {
        if p.envs.contains_key(&file.env) {
            said.push(format!("{} was left out: there is an environment \"{}\" already", file.path, file.env));
            continue;
        }
        let text = std::fs::read_to_string(p.root.join(&file.path)).with_context(|| file.path.clone())?;
        if crate::envfile::parse(&text).is_empty() {
            continue;
        }
        if fresh.insert(file.env.clone()) && !store.project(&name)?.envs.contains_key(&file.env) {
            store.change(|s, _| {
                let env = Env { protected: looks_live(&file.env), ..Env::new()? };
                s.projects.get_mut(&name).context("project")?.envs.insert(file.env.clone(), env);
                Ok(())
            })?;
        }
        for app in apps_of(&p, &file.dir) {
            said.push(format!("{} from {}: {}", file.env, file.path, api::import(store, &name, &file.env, &app, &text)?));
        }
    }
    for env in fresh.iter().filter(|e| looks_live(e)) {
        said.push(format!("{env} is protected: it starts only when you type its name"));
    }
    said.iter().for_each(|s| say(s));
    Ok((name, said))
}

/// The apps a file of variables in this folder is for. One in the project's own folder is for all apps, unless an app
/// lives there.
pub fn apps_of(p: &crate::model::Project, dir: &str) -> Vec<String> {
    let of: Vec<String> = p.apps.iter().filter(|(_, a)| a.dir == dir).map(|(n, _)| n.clone()).collect();
    if of.is_empty() { vec![crate::model::ALL_APPS.to_string()] } else { of }
}

pub fn is_address(text: &str) -> bool {
    let text = text.trim();
    ["https://", "http://", "ssh://"].iter().any(|s| text.starts_with(s)) || (text.starts_with("git@") && text.contains(':'))
}

/// The name of what an address leads to.
fn name_of(address: &str) -> Result<String> {
    let last = address.trim().trim_end_matches('/').trim_end_matches(".git").rsplit(['/', ':']).next().unwrap_or_default();
    let fine = !last.is_empty() && !last.starts_with(['.', '-']) && last.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c));
    if !fine { bail!("that git address has no name at its end") }
    Ok(last.into())
}

/// Where new clones go: next to most of the projects there are.
pub fn usual_folder(store: &Store) -> Option<PathBuf> {
    let mut count: BTreeMap<PathBuf, usize> = BTreeMap::new();
    for parent in store.state.projects.values().filter_map(|p| p.root.parent()) {
        *count.entry(parent.into()).or_default() += 1;
    }
    count.into_iter().max_by_key(|(_, n)| *n).map(|(p, _)| p)
}

/// Fetches a repository with the user's own git. Returns its folder.
pub fn clone(store: &Store, address: &str, into: Option<&Path>, say: run::Say) -> Result<PathBuf> {
    let address = address.trim();
    if !is_address(address) || address.contains(char::is_whitespace) || address.contains(char::is_control) {
        bail!("that isn't a git address. It begins with https://, ssh:// or git@.");
    }
    let name = name_of(address)?;
    let known = crate::docker::distributions();
    let into = match into {
        Some(folder) => folder.to_path_buf(),
        None => usual_folder(store).or_else(|| known.first().and_then(|d| {
            let home = Docker::Wsl(d.clone()).output("sh", &["-c", "mkdir -p ~/projects && echo $HOME/projects"], &Call::default()).ok()?;
            Some(from_wsl(d, String::from_utf8_lossy(&home.stdout).trim()))
        })).or_else(|| dirs::home_dir().map(|h| h.join("projects"))).context("say into which folder")?,
    };
    std::fs::create_dir_all(&into).with_context(|| into.display().to_string())?;
    let folder = into.join(&name);
    if folder.exists() {
        bail!("{} is there already. Import that folder instead.", folder.display());
    }
    let d = crate::docker::wsl_path(&into).map_or(Docker::Here, |(d, _)| Docker::Wsl(known.into_iter().find(|k| k.eq_ignore_ascii_case(&d)).unwrap_or(d)));
    say(&format!("cloning {name}"));
    // It can't ask for a password here, so it fails instead of waiting for one.
    let quiet: BTreeMap<String, String> = [("GIT_TERMINAL_PROMPT", "0"), ("GIT_SSH_COMMAND", "ssh -o BatchMode=yes -o StrictHostKeyChecking=accept-new"), ("GCM_INTERACTIVE", "never")].map(|(k, v)| (k.to_string(), v.to_string())).into();
    let out = d.output("git", &["-c", "protocol.ext.allow=never", "clone", "--quiet", "--", address, &d.path(&folder)?], &Call { env: Some(&quiet), ..Default::default() })?;
    if !out.status.success() {
        let error = String::from_utf8_lossy(&out.stderr).replace(address, "the repository");
        let error = error.lines().rfind(|l| !l.trim().is_empty()).unwrap_or("it ended without a word").to_string();
        bail!("git couldn't clone it: {}", without_login(&error));
    }
    Ok(folder)
}

/// An address can hold a user name and a token.
fn without_login(text: &str) -> String {
    text.split(' ').map(|w| match (w.find("://"), w.find('@')) {
        (Some(a), Some(b)) if a < b => format!("{}{}", &w[..a + 3], &w[b + 1..]),
        _ => w.into(),
    }).collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn env_files_become_environments() {
        let is = |f: &str| env_of(f).map(|(n, r)| format!("{n} {r}"));
        assert_eq!([is(".env"), is(".env.local"), is(".env.development"), is(".env.development.local")].map(Option::unwrap), ["dev 0", "dev 1", "dev 2", "dev 3"]);
        assert_eq!([is(".env.staging"), is(".env.Client_A.local")].map(Option::unwrap), ["staging 0", "client-a 1"]);
        for not in [".env.example", ".env.staging.example", ".env.test", ".envrc", "env", ".env.keys"] {
            assert_eq!(is(not), None, "{not}");
        }
        assert!(looks_live("production") && looks_live("eu-prod") && !looks_live("product-demo"));
    }

    #[test]
    fn addresses_are_told_from_folders() {
        assert!(is_address("git@github.com:me/shop.git") && is_address("https://github.com/me/shop") && !is_address("/home/me/shop") && !is_address("ext::sh -c id"));
        assert_eq!(name_of("git@github.com:me/shop.git").unwrap(), "shop");
        assert_eq!(name_of("https://github.com/me/shop/").unwrap(), "shop");
        assert!(name_of("https://github.com/me/..").is_err());
        assert_eq!(without_login("fatal: https://me:token@github.com/x gone"), "fatal: https://github.com/x gone");
    }
}
