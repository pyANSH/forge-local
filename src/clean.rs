//! Frees disk space. It only takes what can be made again: packages, build output and caches. A folder counts only
//! when git ignores it and tracks nothing in it. Code, `.env` files and local databases are never touched.

use crate::docker::{Call, Docker, wsl_path};
use crate::model::{Project, Store, lock_named};
use crate::run::{self, RELAY_IMAGE};
use anyhow::{Context, Result, bail};
use serde::Serialize;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Item {
    /// `folder:<project>:<path>` or `volume:<place>:<name>`.
    pub id: String,
    /// Empty for what no project here knows any more.
    pub project: String,
    pub name: String,
    pub about: String,
    pub bytes: u64,
    /// Safe to take without a second look.
    pub usual: bool,
}

/// A folder name, and the files of which one has to be next to it (or in it, for a Python environment).
const KNOWN: &[(&str, &[&str])] = &[
    ("node_modules", &["package.json"]),
    (".next", &["package.json"]),
    (".nuxt", &["package.json"]),
    (".output", &["package.json"]),
    (".svelte-kit", &["package.json"]),
    (".turbo", &["package.json"]),
    (".parcel-cache", &["package.json"]),
    (".angular", &["package.json"]),
    (".expo", &["package.json"]),
    (".cache", &["package.json"]),
    ("dist", &["package.json", "pyproject.toml", "setup.py"]),
    ("build", &["package.json", "pyproject.toml", "setup.py", "build.gradle", "build.gradle.kts"]),
    ("out", &["package.json"]),
    ("coverage", &["package.json"]),
    ("target", &["Cargo.toml", "pom.xml"]),
    (".gradle", &["build.gradle", "build.gradle.kts", "settings.gradle", "settings.gradle.kts"]),
    ("Pods", &["Podfile"]),
    ("venv", &["pyvenv.cfg"]),
    (".venv", &["pyvenv.cfg"]),
    (".forge-venv", &["requirements.txt", "pyproject.toml"]),
    ("__pycache__", &[]),
    (".pytest_cache", &[]),
    (".mypy_cache", &[]),
    (".ruff_cache", &[]),
];
const PACKAGES: [&str; 5] = ["node_modules", "venv", ".venv", ".forge-venv", "Pods"];
/// Somebody may have put these there by hand.
const PRECIOUS: [&str; 9] = [".env*", "*.pem", "*.key", "*.jks", "*.keystore", "*.p12", "*.db", "*.sqlite*", "*.dump"];
/// Smaller ones aren't worth a line.
const LEAST: u64 = 1024 * 1024;

/// For every path: is it git's to forget (yes, no, or none without git), its size in kilobytes, and a precious file in it.
const JUDGE: &str = r#"for p in "$@"; do
d=$(dirname "$p"); s=none; k=0; f=
if [ -e "$d/.git" ] || git -C "$d" rev-parse --is-inside-work-tree >/dev/null 2>&1; then
  s=no; if git -C "$d" check-ignore -q -- "$p" 2>/dev/null && [ -z "$(git -C "$d" ls-files -- "$p" | head -n 1)" ]; then s=yes; fi
fi
case "$p" in */node_modules|*/venv|*/.venv|*/.forge-venv|*/Pods) ;; *) f=$(find "$p" -type f \( PRECIOUS \) 2>/dev/null | head -n 1 | tr '\t\n' '  '); [ -n "$(find "$p" -mindepth 1 -name .git 2>/dev/null | head -n 1)" ] && s=no;; esac
[ "$s" = no ] || k=$(du -sk -- "$p" 2>/dev/null | cut -f1)
printf '%s\t%s\t%s\n' "$s" "${k:-0}" "${f##*/}"
done"#;

/// What could go. Without a project: everything of this Forge, and what former projects left in Docker.
pub fn look(store: &Store, project: Option<&str>, say: run::Say) -> Result<Vec<Item>> {
    let mut all = Vec::new();
    match project {
        Some(name) => all.extend(of_project(store, name)?),
        None => {
            for name in store.state.projects.keys() {
                say(&format!("looking at {name}"));
                match of_project(store, name) {
                    Ok(items) => all.extend(items),
                    // Its folder may be gone. The others still count.
                    Err(error) => say(&format!("{name}: {error:#}")),
                }
            }
            say("looking for what former projects left");
            all.extend(left_over(store)?);
        }
    }
    all.sort_by(|a, b| (&a.project, b.bytes).cmp(&(&b.project, a.bytes)));
    Ok(all)
}

fn of_project(store: &Store, name: &str) -> Result<Vec<Item>> {
    let p = store.project(name)?;
    let d = store.docker(name)?;
    let root = d.real_path(&p.root)?;
    let mut found = Vec::new();
    walk(&root, 0, &mut found);
    for path in p.init.iter().flat_map(|s| s.makes.iter().map(|m| made_at(p, &s.app, m))).filter_map(|m| Some(root.join(m?))) {
        if path.is_dir() && !found.contains(&path) && !found.iter().any(|f| path.starts_with(f)) {
            found.push(path);
        }
    }
    let mut out = Vec::new();
    for (path, (git, bytes, precious)) in found.iter().zip(judge(&d, &found)?) {
        let last = path.file_name().unwrap_or_default().to_string_lossy();
        let packages = PACKAGES.contains(&last.as_ref());
        // Without git nobody says whether a folder can be made again, except for packages.
        if bytes < LEAST || !(git == "yes" || (git == "none" && packages)) {
            continue;
        }
        let short = path.strip_prefix(&root)?.to_string_lossy().replace('\\', "/");
        let about = match &precious {
            Some(file) => format!("has {file} in it, so look first"),
            None if packages => "installed packages".into(),
            None => "build output or cache".into(),
        };
        out.push(Item { id: format!("folder:{name}:{short}"), project: name.into(), name: short, about, bytes, usual: precious.is_none() });
    }
    let start = format!("fg-packages-{name}-");
    let own: BTreeSet<String> = p.apps.keys().map(|a| format!("{start}{a}")).collect();
    // Docker may be off. The folders can go all the same.
    let volumes: Vec<String> = run::volumes(&d, &start).unwrap_or_default().into_iter().filter(|v| own.contains(v)).collect();
    for (volume, bytes) in sized(&d, &volumes)? {
        let app = &volume[start.len()..];
        out.push(Item { id: format!("volume:{}:{volume}", d.name()), project: name.into(), name: format!("packages of {app}"), about: "in Docker, installed again at the next start".into(), bytes, usual: true });
    }
    Ok(out)
}

/// A folder that a step makes, relative to the project.
pub fn made_at(p: &Project, app: &str, made: &str) -> Option<PathBuf> {
    Some(Path::new(&p.apps.get(app)?.dir).components().filter(|c| !matches!(c, std::path::Component::CurDir)).collect::<PathBuf>().join(made))
}

fn walk(dir: &Path, depth: usize, found: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let mut folders = Vec::new();
    let mut names = BTreeSet::new();
    for e in entries.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        // A link to a folder is no folder here: what it leads to may be somebody else's.
        if e.file_type().is_ok_and(|t| t.is_dir()) {
            folders.push((name, e.path()));
        } else {
            names.insert(name);
        }
    }
    folders.sort();
    for (name, path) in folders {
        if let Some((_, beside)) = KNOWN.iter().find(|(known, _)| *known == name) {
            let inside = beside.contains(&"pyvenv.cfg") && path.join("pyvenv.cfg").exists();
            if beside.is_empty() || inside || beside.iter().any(|b| names.contains(*b)) {
                found.push(path);
                continue;
            }
        }
        if name != ".git" && name != "node_modules" && depth < 5 {
            walk(&path, depth + 1, found);
        }
    }
}

type Verdict = (String, u64, Option<String>);

fn judge(d: &Docker, paths: &[PathBuf]) -> Result<Vec<Verdict>> {
    if paths.is_empty() {
        return Ok(vec![]);
    }
    if cfg!(windows) && (*d == Docker::Here || wsl_path(&paths[0]).is_none()) {
        return Ok(paths.iter().map(|p| judge_here(p)).collect());
    }
    let names = PRECIOUS.map(|n| format!("-name '{n}'")).join(" -o ");
    let script = JUDGE.replace("PRECIOUS", &names);
    let mut out = Vec::new();
    // A command line has a limit.
    for some in paths.chunks(200) {
        let mut args = vec!["-c".to_string(), script.clone(), "sh".into()];
        for p in some {
            args.push(d.path(p)?);
        }
        let text = d.output("sh", &args, &Call::default())?;
        let lines: Vec<Verdict> = String::from_utf8_lossy(&text.stdout)
            .lines()
            .filter_map(|l| {
                let mut f = l.split('\t');
                Some((f.next()?.to_string(), f.next()?.parse::<u64>().ok()? * 1024, f.next().map(str::trim).filter(|f| !f.is_empty()).map(String::from)))
            })
            .collect();
        if lines.len() != some.len() {
            bail!("the folders couldn't be measured: {}", String::from_utf8_lossy(&text.stderr).trim());
        }
        out.extend(lines);
    }
    Ok(out)
}

/// The same on Windows itself, where there is no shell for it.
fn judge_here(path: &Path) -> Verdict {
    let dir = path.parent().unwrap_or(path);
    let git = |args: &[&str]| crate::docker::command("git").arg("-C").arg(dir).args(args).arg("--").arg(path).output().ok();
    let inside = crate::docker::command("git").arg("-C").arg(dir).args(["rev-parse", "--is-inside-work-tree"]).output().is_ok_and(|o| o.status.success());
    let ignored = || git(&["check-ignore", "-q"]).is_some_and(|o| o.status.success()) && git(&["ls-files"]).is_some_and(|o| o.status.success() && o.stdout.is_empty());
    let (mut bytes, mut precious, mut repository) = (0, None, false);
    measure(path, &mut |file, size, is_dir| {
        bytes += size;
        repository |= file == ".git";
        let ends = [".pem", ".key", ".jks", ".keystore", ".p12", ".db", ".dump"].iter().any(|e| file.ends_with(e));
        if !is_dir && (file.starts_with(".env") || ends || file.contains(".sqlite")) {
            precious.get_or_insert(file.to_string());
        }
    });
    if PACKAGES.contains(&path.file_name().unwrap_or_default().to_string_lossy().as_ref()) {
        (precious, repository) = (None, false);
    }
    (if !inside { "none" } else if ignored() && !repository { "yes" } else { "no" }.into(), bytes, precious)
}

fn measure(dir: &Path, each: &mut dyn FnMut(&str, u64, bool)) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let Ok(kind) = e.file_type() else { continue };
        each(&e.file_name().to_string_lossy(), if kind.is_file() { e.metadata().map_or(0, |m| m.len()) } else { 0 }, kind.is_dir());
        if kind.is_dir() {
            measure(&e.path(), each);
        }
    }
}

/// Volumes and their sizes.
fn sized(d: &Docker, volumes: &[String]) -> Result<Vec<(String, u64)>> {
    if volumes.is_empty() {
        return Ok(vec![]);
    }
    let mut args: Vec<String> = ["run", "--rm", "--network", "none"].map(String::from).to_vec();
    for (i, v) in volumes.iter().enumerate() {
        args.extend(["--mount".into(), format!("type=volume,source={v},target=/v/{i},readonly")]);
    }
    args.extend(["--entrypoint", "sh", RELAY_IMAGE, "-c", "for i in $(ls /v); do echo $i $(du -sk /v/$i | cut -f1); done"].map(String::from));
    let text = d.run(&args)?;
    Ok(text.lines().filter_map(|l| {
        let (i, k) = l.split_once(' ')?;
        Some((volumes.get(i.parse::<usize>().ok()?)?.clone(), k.parse::<u64>().ok()? * 1024))
    }).collect())
}

/// Volumes that removed projects and environments of this Forge left behind, never those of another Forge.
fn left_over(store: &Store) -> Result<Vec<Item>> {
    let mut out = Vec::new();
    for d in store.dockers() {
        let here: Vec<(&String, &Project)> = store.state.projects.iter().filter(|(_, p)| Docker::named(&p.place) == d).collect();
        let known = |v: &str| here.iter().any(|(name, p)| {
            p.apps.keys().any(|a| v == format!("fg-packages-{name}-{a}")) || p.envs.values().any(|e| v.starts_with(&format!("fg-data-{name}-{}-", e.id)) || v.starts_with(&format!("fg-save-{name}-{}-", e.id)))
        });
        for (kind, about) in [("packages", "packages of a project that isn't in Forge any more"), ("data", "a local database of a project or environment that isn't in Forge any more"), ("save", "a restore point of a project or environment that isn't in Forge any more")] {
            let start = format!("fg-{kind}-");
            let volumes: Vec<String> = run::volumes(&d, &start).unwrap_or_default().into_iter().filter(|v| store.state.left(v) && !known(v)).collect();
            for some in volumes.chunks(100) {
                out.extend(sized(&d, some)?.into_iter().map(|(volume, bytes)| Item {
                    id: format!("volume:{}:{volume}", d.name()), project: String::new(), name: volume[start.len()..].into(), about: about.into(), bytes, usual: kind == "packages",
                }));
            }
        }
    }
    Ok(out)
}

/// Deletes the chosen ones of what `look` finds now. Returns how many bytes that freed and what couldn't go.
/// `sure`: a person agreed to lose those that aren't `usual`.
pub fn clean(store: &mut Store, project: Option<&str>, ids: &[String], sure: bool, say: run::Say) -> Result<(u64, Vec<String>)> {
    let items: Vec<Item> = look(store, project, &|_| {})?.into_iter().filter(|i| ids.contains(&i.id)).collect();
    if items.is_empty() {
        bail!("nothing of that is there any more");
    }
    if let Some(item) = items.iter().find(|i| !i.usual && !sure) {
        bail!("{} ({}) can't be made again, so a person has to confirm it", item.name, item.about);
    }
    let (mut freed, mut kept) = (0, Vec::new());
    let names: BTreeSet<String> = items.iter().map(|i| i.project.clone()).collect();
    for name in names {
        let mine: Vec<&Item> = items.iter().filter(|i| i.project == name).collect();
        // Nobody may start it while its packages disappear.
        let _busy = match name.as_str() {
            "" => None,
            _ => match lock_named(&store.dir, &name) {
                Ok(lock) => Some(lock),
                Err(error) => {
                    kept.push(format!("{error:#}"));
                    continue;
                }
            },
        };
        if !name.is_empty() && run::current(store, &name).is_ok() {
            kept.push(format!("{name} is running. Stop it first."));
            continue;
        }
        let mut gone = false;
        for item in mine {
            say(&format!("deleting {}", [name.as_str(), &item.name].into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join(": ")));
            match take(store, item) {
                Ok(()) => {
                    freed += item.bytes;
                    gone = true;
                }
                Err(error) => kept.push(format!("{}: {error:#}", item.name)),
            }
        }
        if gone && !name.is_empty() {
            // Its set-up steps run again at the next start.
            store.change(|s, _| Ok(s.projects.get_mut(&name).map(|p| p.done.clear())))?;
        }
    }
    Ok((freed, kept))
}

fn take(store: &Store, item: &Item) -> Result<()> {
    if let Some((place, volume)) = item.id.strip_prefix("volume:").and_then(|v| v.rsplit_once(':')) {
        return Docker::named(place).run(&["volume", "rm", volume]).map(|_| ());
    }
    let path = item.id.strip_prefix("folder:").and_then(|f| f.split_once(':')).context("unknown")?.1;
    let d = store.docker(&item.project)?;
    let root = d.real_path(&store.project(&item.project)?.root)?;
    let folder = root.join(path);
    // It may have become a link since it was looked at.
    if d.real_path(&folder)? != folder || folder == root || !folder.starts_with(&root) {
        bail!("it leads somewhere else");
    }
    if cfg!(windows) && (d == Docker::Here || wsl_path(&folder).is_none()) || cfg!(not(windows)) {
        return std::fs::remove_dir_all(&folder).context("couldn't be deleted completely");
    }
    // Many small files take minutes from Windows, and a moment from inside.
    let out = d.output("rm", &["-rf", "--", &d.path(&folder)?], &Call::default())?;
    if !out.status.success() {
        bail!("couldn't be deleted completely: {}", String::from_utf8_lossy(&out.stderr).lines().next().unwrap_or_default());
    }
    Ok(())
}

pub fn size(bytes: u64) -> String {
    match bytes as f64 / 1024.0 / 1024.0 {
        m if m >= 1000.0 => format!("{:.1} GB", m / 1024.0),
        m => format!("{m:.0} MB"),
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn only_what_git_forgets_can_go() {
        let root = std::env::temp_dir().join(format!("forge-clean-{}", std::process::id()));
        let file = |path: &str, bytes: usize| {
            let path = root.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, vec![b'x'; bytes]).unwrap();
        };
        let big = 2 * 1024 * 1024;
        file("package.json", 2);
        std::fs::write(root.join(".gitignore"), "node_modules/\ndist\n.next\nuploads\n").unwrap();
        for f in ["node_modules/a.js", "dist/a.js", ".next/a.js", "build/a.js", "uploads/a.jpg", "docs/dist/a.js", "web/dist/.env", "web/dist/a.js", "web/package.json"] {
            file(f, big);
        }
        let git = |args: &[&str]| assert!(std::process::Command::new("git").arg("-C").arg(&root).args(args).output().unwrap().status.success());
        git(&["init", "-q"]);
        // Tracked although it is ignored: it can't be made again.
        git(&["add", "-f", ".next/a.js"]);
        let mut found = Vec::new();
        walk(&root, 0, &mut found);
        let said = judge(&Docker::Here, &found).unwrap();
        let of = |name: &str| found.iter().position(|f| *f == root.join(name)).map(|i| said[i].clone());
        assert_eq!(of("node_modules").unwrap().0, "yes");
        assert!(of("node_modules").unwrap().1 >= LEAST);
        assert_eq!(of("dist").unwrap().0, "yes");
        assert_eq!(of(".next").unwrap().0, "no");
        assert_eq!(of("build").unwrap().0, "no");
        assert_eq!(of("web/dist").unwrap().2.as_deref(), Some(".env"));
        assert!(of("uploads").is_none() && of("docs/dist").is_none());
        std::fs::remove_dir_all(&root).unwrap();
    }
}
