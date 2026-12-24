//! Looks at a folder and works out which apps are in it, how to run them and which services they need.

use crate::envfile;
use crate::model::{App, Button, Step, slug};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub const RECIPE: &str = "forge.toml";
const SKIP: &[&str] = &["node_modules", "dist", "build", "target", "vendor", "venv", "coverage", "__pycache__", "graphify-out"];

#[derive(Serialize, Deserialize)]
struct Recipe {
    apps: BTreeMap<String, App>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    buttons: BTreeMap<String, Button>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    init: Vec<Step>,
}

pub struct Found {
    pub apps: BTreeMap<String, App>,
    pub buttons: BTreeMap<String, Button>,
    pub init: Vec<Step>,
    /// Second checkouts of a repository (git worktrees). Not added on their own.
    pub copies: BTreeMap<String, App>,
}

pub fn project(root: &Path) -> Result<Found> {
    if let Ok(text) = std::fs::read_to_string(root.join(RECIPE)) {
        let mut recipe: Recipe = toml::from_str(&text).context("forge.toml")?;
        // It can come from anyone, whatever it says about itself.
        // And a command that reads as risky is, even when it says it isn't.
        let apps = &recipe.apps;
        let judged = |app: &str, command: &str| apps.get(app).is_some_and(|a| risky(root, a, command));
        for b in recipe.buttons.values_mut() {
            b.agent = true;
            b.risky |= b.app.as_deref().zip(b.command.as_deref()).is_some_and(|(a, c)| judged(a, c)) || b.commands.iter().any(|(a, c)| judged(a, c));
        }
        for s in &mut recipe.init {
            s.agent = true;
            s.risky |= judged(&s.app, &s.command);
        }
        for a in recipe.apps.values_mut() {
            a.migrate_by_agent = a.migrate.is_some();
        }
        return Ok(Found { apps: recipe.apps, buttons: recipe.buttons, init: recipe.init, copies: BTreeMap::new() });
    }
    let mut found = Found { apps: BTreeMap::new(), buttons: BTreeMap::new(), init: vec![], copies: BTreeMap::new() };
    walk(root, root, 0, &mut found)?;
    Ok(found)
}

pub fn recipe_text(apps: &BTreeMap<String, App>, buttons: &BTreeMap<String, Button>, init: &[Step]) -> Result<String> {
    let init = init.iter().map(|s| Step { agent: false, ..s.clone() }).collect();
    let buttons = buttons.iter().map(|(n, b)| (n.clone(), Button { agent: false, ..b.clone() })).collect();
    let apps = apps.iter().map(|(n, a)| (n.clone(), App { migrate_by_agent: false, ..a.clone() })).collect();
    Ok(format!("# How Forge runs this project. No secrets belong here.\n\n{}", toml::to_string_pretty(&Recipe { apps, buttons, init })?))
}

fn walk(root: &Path, dir: &Path, depth: usize, found: &mut Found) -> Result<()> {
    if let Some(app) = app(root, dir)? {
        let copy = depth > 0 && dir.join(".git").is_file();
        let base = slug(&dir.file_name().unwrap_or_default().to_string_lossy());
        let into = if copy { &mut found.copies } else { &mut found.apps };
        let name = if into.contains_key(&base) { slug(&app.dir) } else { base };
        into.insert(name, app);
    }
    if depth >= 3 {
        return Ok(());
    }
    let mut folders: Vec<PathBuf> = std::fs::read_dir(dir)?.flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir())).map(|e| e.path()).collect();
    folders.sort();
    for folder in folders {
        let name = folder.file_name().unwrap_or_default().to_string_lossy().to_string();
        // Inside an app only the usual places of a monorepo are worth a look.
        let deeper = depth == 0 || ["apps", "packages", "services"].contains(&name.as_str()) || ["apps", "packages", "services"].contains(&dir.file_name().unwrap_or_default().to_string_lossy().as_ref());
        if deeper && !name.starts_with('.') && !SKIP.contains(&name.as_str()) {
            walk(root, &folder, depth + 1, found)?;
        }
    }
    Ok(())
}

fn read(path: PathBuf) -> Option<String> {
    std::fs::read_to_string(path).ok()
}

fn app(root: &Path, dir: &Path) -> Result<Option<App>> {
    let relative = dir.strip_prefix(root)?.to_string_lossy().replace('\\', "/");
    let mut app = if let Some(text) = read(dir.join("package.json")) {
        let Ok(package) = serde_json::from_str::<Value>(&text) else { return Ok(None) };
        match node(root, dir, &package) {
            Some(app) => app,
            None => return Ok(None),
        }
    } else if dir.join("requirements.txt").exists() || dir.join("pyproject.toml").exists() {
        match python(dir) {
            Some(app) => app,
            None => return Ok(None),
        }
    } else if dir.join("go.mod").exists() && dir.join("main.go").exists() {
        App { image: "golang:1.26-bookworm".into(), run: "go run .".into(), port: 8080, ..Default::default() }
    } else {
        return Ok(None);
    };
    app.dir = if relative.is_empty() { ".".into() } else { relative };
    if let Some(text) = [".env.example", ".env.sample", ".env.template"].iter().find_map(|f| read(dir.join(f))) {
        app.example = envfile::parse(&text).into_iter().map(|(k, v)| (k.clone(), if looks_secret(&k) { String::new() } else { v })).collect();
        if let Some(port) = app.example.get("PORT").and_then(|p| p.parse().ok()).filter(|_| !app.fixed_port) {
            app.port = port;
        }
    }
    Ok(Some(app))
}

pub fn looks_secret(name: &str) -> bool {
    ["KEY", "SECRET", "PASS", "TOKEN", "CREDENTIAL"].iter().any(|w| name.to_uppercase().contains(w))
}

const LOCKS: &[(&str, &str)] = &[("pnpm", "pnpm-lock.yaml"), ("npm", "package-lock.json"), ("yarn", "yarn.lock")];

/// The package manager a project says it uses, or else the one whose lock file was updated last: old ones stay around.
fn manager(dir: &Path, package: &Value) -> &'static str {
    let said = package["packageManager"].as_str().and_then(|m| m.split('@').next());
    let newest = || LOCKS.iter().filter_map(|(m, f)| Some((dir.join(f).metadata().ok()?.modified().ok()?, *m))).max().map(|(_, m)| m);
    LOCKS.iter().map(|(m, _)| *m).find(|m| Some(*m) == said).or_else(newest).unwrap_or("npm")
}

fn node(root: &Path, dir: &Path, package: &Value) -> Option<App> {
    let script = |name: &str| package["scripts"][name].as_str();
    let name = ["dev", "start:dev", "develop", "serve", "start"].into_iter().find(|n| script(n).is_some())?;
    let command = script(name)?;
    let has = |d: &str| package["dependencies"].get(d).is_some() || package["devDependencies"].get(d).is_some();
    let runtime = |d: &str| package["dependencies"].get(d).is_some();
    let version = [".nvmrc", ".node-version"]
        .iter()
        .find_map(|f| read(dir.join(f)))
        .map(|v| v.trim().trim_start_matches('v').to_string())
        .filter(|v| !v.is_empty() && v.chars().all(|c| c.is_ascii_digit() || c == '.'))
        .or_else(|| package["engines"]["node"].as_str().map(|v| v.chars().skip_while(|c| !c.is_ascii_digit()).take_while(char::is_ascii_digit).collect()).filter(|v: &String| !v.is_empty()))
        .unwrap_or_else(|| "24".into());
    let own_lock = LOCKS.iter().any(|(_, f)| dir.join(f).exists());
    let workspace = root != dir
        && !own_lock
        && (root.join("pnpm-workspace.yaml").exists() || read(root.join("package.json")).and_then(|t| serde_json::from_str::<Value>(&t).ok()).is_some_and(|p| p["workspaces"] != Value::Null));
    let here = dir;
    let dir = if workspace { root } else { dir };
    let manager = manager(dir, package);
    let install = match manager {
        "pnpm" => "npx --yes pnpm@10 install --frozen-lockfile".to_string(),
        "yarn" if read(dir.join("yarn.lock")).is_some_and(|l| l.contains("__metadata:")) => {
            let version = package["packageManager"].as_str().and_then(|m| m.strip_prefix("yarn@")).map_or("4", |v| v.split('+').next().unwrap_or("4"));
            // Folders instead of zip archives: tools that know nothing of Yarn keep working.
            format!("YARN_NODE_LINKER=node-modules YARN_ENABLE_GLOBAL_CACHE=false YARN_CACHE_FOLDER=/tmp/yarn YARN_INSTALL_STATE_PATH=node_modules/.yarn-install-state.gz npx --yes @yarnpkg/cli-dist@{version} install --immutable")
        }
        "yarn" => "npx --yes yarn@1 install --frozen-lockfile".into(),
        _ if dir.join("package-lock.json").exists() => "npm ci || npm ci --legacy-peer-deps".into(),
        _ => "npm install --no-package-lock || npm install --no-package-lock --legacy-peer-deps".into(),
    };
    let lock = LOCKS.iter().find(|(m, f)| *m == manager && dir.join(f).exists()).map_or("package.json", |(_, f)| f);
    let dir = here;
    let run_script = |s: &str| run_script(manager, s);
    let vite = has("vite") && command.contains("vite");
    let port = flag_port(command)
        .or_else(|| if vite { ["vite.config.ts", "vite.config.js", "vite.config.mjs"].iter().find_map(|f| number_after(&read(dir.join(f))?, "port:")) } else { None })
        .or_else(|| if vite { Some(5173) } else { entry_port(dir, package) })
        .unwrap_or(3000);
    let mut needs = Vec::new();
    for (service, names) in [
        ("postgres", &["pg", "postgres", "pgvector", "@neondatabase/serverless"][..]),
        ("mysql", &["mysql", "mysql2"]),
        ("mongo", &["mongodb", "mongoose"]),
        ("redis", &["redis", "ioredis", "bullmq", "bull"]),
        ("opensearch", &["@opensearch-project/opensearch", "@elastic/elasticsearch"]),
        ("mail", &["nodemailer"]),
    ] {
        if names.iter().any(|n| runtime(n)) {
            needs.push(service.to_string());
        }
    }
    if let Some(schema) = read(dir.join("prisma/schema.prisma")) {
        for (word, service) in [("\"postgresql\"", "postgres"), ("\"mysql\"", "mysql"), ("\"mongodb\"", "mongo")] {
            if schema.contains(word) && !needs.iter().any(|n| n == service) {
                needs.push(service.into());
            }
        }
    }
    if package["dependencies"].as_object().is_some_and(|d| d.keys().any(|k| k.starts_with("@aws-sdk/client-") || k == "aws-sdk")) {
        needs.push("aws".into());
    }
    let migrate = ["migrations", "migrate", "db:migrate", "migrate:deploy", "migration:run"]
        .iter()
        .find(|s| script(s).is_some())
        .map(|s| run_script(s))
        .or_else(|| dir.join("prisma/migrations").exists().then(|| "npx prisma migrate deploy".into()));
    Some(App {
        base: workspace.then(|| ".".into()),
        image: format!("node:{version}-bookworm-slim"),
        install: Some(install),
        packages: Some("node_modules".into()),
        lock_files: vec![lock.into()],
        run: run_script(name),
        migrate,
        run_changes_database: changes_database(package, name, 0),
        port,
        fixed_port: vite,
        needs,
        aws_profiles: command.split_whitespace().filter_map(|w| w.strip_prefix("AWS_PROFILE=")).map(String::from).collect(),
        ..Default::default()
    })
}

fn run_script(manager: &str, script: &str) -> String {
    if manager == "pnpm" { format!("npx --yes pnpm@10 run {script}") } else { format!("npm run {script}") }
}

/// A script of a package.json.
#[derive(Serialize, Debug, PartialEq)]
pub struct Script {
    pub name: String,
    /// What it says.
    pub text: String,
    /// The command that runs it.
    pub run: String,
    /// It keeps running, like a server. The others end by themselves.
    pub serves: bool,
    /// It may change something that can't be undone, so a person confirms every run and agents can't run it.
    pub risky: bool,
    /// The same, for windows before 0.7.
    pub careful: bool,
}

/// What an app's package.json offers, as it is now.
pub fn scripts(root: &Path, app: &App) -> Vec<Script> {
    let package = |dir: &Path| read(dir.join("package.json")).and_then(|t| serde_json::from_str::<Value>(&t).ok()).unwrap_or(Value::Null);
    let own = package(&root.join(&app.dir));
    let Some(all) = own["scripts"].as_object() else { return vec![] };
    let base = root.join(app.base.as_deref().unwrap_or(&app.dir));
    let manager = manager(&base, &package(&base));
    all.iter()
        // npm runs these by itself, around another script or while installing.
        .filter(|(name, _)| !["prepare", "prepublish", "prepublishOnly", "install"].contains(&name.as_str()) && !["pre", "post"].iter().any(|p| name.strip_prefix(p).is_some_and(|rest| all.contains_key(rest) || rest == "install")))
        // A name that a shell would read as more than a name is left out.
        .filter(|(name, _)| !name.starts_with('-') && name.chars().all(|c| c.is_ascii_alphanumeric() || "-_:./@".contains(c)))
        .filter_map(|(name, text)| Some(Script { name: name.clone(), text: text.as_str()?.into(), run: run_script(manager, name), serves: serves(name), risky: careful(&own, name, false, 0), careful: careful(&own, name, false, 0) }))
        .collect()
}

/// Words of commands that push, undo, delete or deploy.
const RISKY: [&str; 23] = ["undo", "revert", "rollback", "reset", "drop", "delete", "remove", "destroy", "truncate", "wipe", "purge", "prune", "clean", "push", "deploy", "publish", "release", "upload", "migrat", "seed", "rm -", "rimraf", "--force"];

/// The same for a command that prepares and starts an app or fills its database: it publishes, or deletes files.
const RISKY_LOCALLY: [&str; 15] = ["rm -", "rimraf", "git push", "git reset", "git clean", "docker push", "deploy", "publish", "upload", "run release", "yarn release", "pnpm release", "npm:release", "gh release", "semantic-release"];

/// `local`: it is how an app installs, prepares its database, starts, or fills that database. That changes and empties
/// the local database as a matter of course, and Forge keeps it off remote ones.
fn reads_risky(text: &str, local: bool) -> bool {
    let text = text.to_lowercase();
    if !local {
        return RISKY.iter().any(|w| text.contains(w));
    }
    // `prisma migrate deploy` only makes the tables, and `uploads` is a folder.
    let text = ["migrate deploy", "migrate:deploy", "uploads"].iter().fold(text, |t, usual| t.replace(usual, ""));
    RISKY_LOCALLY.iter().any(|w| text.contains(w))
}

/// A command can do what can't be undone: by its own words, or by those of the package.json scripts it runs.
pub fn risky(root: &Path, app: &App, command: &str) -> bool {
    let package = package_of(root, app);
    reads_risky(command, false) || called(&package, command).any(|w| careful(&package, w, false, 0))
}

/// The same for a command that an agent makes a part of every start, or the seed of a local database.
pub fn risky_locally(root: &Path, app: &App, command: &str) -> bool {
    let package = package_of(root, app);
    let command = tidied(&package, command, 0);
    reads_risky(&command, true) || called(&package, &command).any(|w| careful(&package, w, true, 0))
}

fn package_of(root: &Path, app: &App) -> Value {
    read(root.join(&app.dir).join("package.json")).and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null)
}

/// The scripts of a package.json that a command names, also in quotes: `concurrently "npm:build" 'npm run ship'`.
fn called<'a>(package: &'a Value, command: &'a str) -> impl Iterator<Item = &'a str> {
    command.split(|c: char| c.is_whitespace() || ";&|()".contains(c)).map(|w| w.trim_matches(['"', '\'', '`']).trim_start_matches("npm:")).filter(|w| package["scripts"][w].is_string())
}

/// A command without its parts that only delete build output, by themselves or through a script: `rimraf dist`.
/// `depth`: how many scripts deep it is written; 0 is the command itself.
fn tidied(package: &Value, command: &str, depth: usize) -> String {
    const BUILT: [&str; 12] = ["dist", "build", "out", ".next", ".nuxt", ".output", ".turbo", ".cache", "coverage", "storybook-static", "public/build", "tsconfig.tsbuildinfo"];
    // Some projects keep their own code in these. A script of the project knows that; a command given from outside may not.
    const MAYBE_BUILT: [&str; 5] = ["lib", "types", "es", "esm", "cjs"];
    let script = |name: &str| package["scripts"][name].as_str();
    // One of these, or something in it: `./dist/*`.
    let built = |path: &str| {
        let path = path.trim_start_matches("./");
        let of = |folders: &[&str]| folders.iter().any(|f| path.strip_prefix(f).is_some_and(|rest| rest.is_empty() || rest.starts_with('/')));
        path.chars().all(|c| c.is_ascii_alphanumeric() || "-_./*".contains(c)) && !path.contains("..") && (of(&BUILT) || (depth > 0 && of(&MAYBE_BUILT)))
    };
    let only_tidies = |part: &str| {
        let words: Vec<&str> = part.split_whitespace().map(|w| w.trim_matches(['"', '\''])).skip_while(|w| ["npx", "--yes", "-y", "shx"].contains(w)).collect();
        match words.as_slice() {
            ["npm" | "yarn" | "pnpm" | "bun", "run", name] | ["yarn" | "pnpm" | "bun", name] => {
                depth < 5 && ["pre", "post"].iter().all(|p| script(&format!("{p}{name}")).is_none()) && script(name).is_some_and(|text| tidied(package, text, depth + 1).is_empty())
            }
            ["rm" | "rimraf", rest @ ..] => rest.iter().all(|w| built(w) || w.strip_prefix('-').is_some_and(|flag| flag.chars().all(|c| c.is_ascii_alphabetic() || c == '-'))),
            _ => false,
        }
    };
    command.split("&&").filter(|part| !only_tidies(part)).collect::<Vec<_>>().join("&&")
}

/// Judged by the words in a script, in those npm runs around it and in the scripts they call.
fn careful(package: &Value, name: &str, local: bool, depth: usize) -> bool {
    let text = |name: &str| package["scripts"][name].as_str().unwrap_or_default();
    // Emptying `dist` before a build is no reason to ask a person each time.
    let around = ["pre", "post"].map(|p| tidied(package, text(&format!("{p}{name}")), 1));
    let own = if local { tidied(package, text(name), 1) } else { text(name).to_string() };
    name == "eject" || reads_risky(name, local) || [own].iter().chain(&around).any(|text| reads_risky(text, local) || called(package, text).any(|w| w != name && depth < 4 && careful(package, w, local, depth + 1)))
}

fn serves(name: &str) -> bool {
    ["dev", "develop", "start", "serve", "server", "watch", "preview"].contains(&name.split([':', '-', '.']).next().unwrap_or_default())
}

/// The app with another start command. What the command does to the database and its port are worked out again.
pub fn with_command(root: &Path, app: &App, command: &str) -> (App, Option<u16>) {
    let mut app = app.clone();
    if command == app.run {
        return (app, None);
    }
    let dir = root.join(&app.dir);
    let package = read(dir.join("package.json")).and_then(|t| serde_json::from_str::<Value>(&t).ok()).unwrap_or(Value::Null);
    let script = command.split_whitespace().find_map(|w| package["scripts"][w].as_str());
    // What a command that is no script does can't be known, so a warning about the usual one stays.
    app.run_changes_database = command_changes(&package, command, 0) || (app.run_changes_database && script.is_none());
    let port = flag_port(command).or_else(|| script.and_then(flag_port)).or_else(|| [Some(command), script].iter().flatten().any(|c| c.contains("vite preview")).then_some(4173));
    if let Some(port) = port {
        (app.port, app.fixed_port) = (port, true);
    }
    app.run = command.into();
    (app, port)
}

/// Whether a script, or one it calls (npm also runs `pre…` and `post…`), migrates or seeds.
fn changes_database(package: &Value, name: &str, depth: usize) -> bool {
    if depth > 4 {
        return false;
    }
    [format!("pre{name}"), name.to_string(), format!("post{name}")].iter().any(|script| {
        package["scripts"][script].as_str().is_some_and(|command| command_changes(package, command, depth))
    })
}

fn command_changes(package: &Value, command: &str, depth: usize) -> bool {
    let lower = command.to_lowercase();
    if ["migrat", "seed", "db push", "db:push", "schema:sync", "db reset"].iter().any(|w| lower.contains(w)) {
        return true;
    }
    command.split([';', '&', '|', '\n', '(', ')']).any(|part| {
        // `npm run x`, `yarn x`, `pnpm@10 x`, `run-p x y`, `concurrently "npm:x"`: every script named after the runner.
        let runner = |w: &&str| ["npm", "yarn", "pnpm", "bun", "run-s", "run-p", "npm-run-all", "concurrently"].contains(&w.trim_matches(['"', '\'']).split('@').next().unwrap_or_default());
        part.split_whitespace().skip_while(|w| !runner(w)).skip(1).map(|w| w.trim_matches(['"', '\'']).trim_start_matches("npm:")).any(|w| package["scripts"][w].is_string() && changes_database(package, w, depth + 1))
    })
}

/// The same for a whole start command, with the scripts as they are in the folder now.
pub fn run_changes_database(dir: &Path, command: &str) -> bool {
    let package = read(dir.join("package.json")).and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null);
    command_changes(&package, command, 0)
}

fn python(dir: &Path) -> Option<App> {
    let requirements = read(dir.join("requirements.txt"));
    let text = [requirements.clone(), read(dir.join("pyproject.toml"))].into_iter().flatten().collect::<Vec<_>>().join("\n").to_lowercase();
    let module = ["main", "app", "server"].into_iter().find(|m| dir.join(format!("{m}.py")).exists());
    let (run, port) = if dir.join("manage.py").exists() {
        ("python manage.py runserver 0.0.0.0:8000".to_string(), 8000)
    } else if text.contains("fastapi") {
        (format!("uvicorn {}:app --reload --port 8000", module?), 8000)
    } else if text.contains("flask") {
        (format!("flask --app {} run --debug --port 5000", module?), 5000)
    } else if text.contains("streamlit") {
        (format!("streamlit run {}.py --server.port 8501 --server.headless true", module?), 8501)
    } else {
        return None;
    };
    let needs = [("postgres", &["psycopg", "asyncpg"][..]), ("mysql", &["pymysql", "mysqlclient"]), ("mongo", &["pymongo", "motor"]), ("redis", &["redis", "celery"]), ("aws", &["boto3"])]
        .into_iter()
        .filter(|(_, names)| names.iter().any(|n| text.contains(n)))
        .map(|(s, _)| s.to_string())
        .collect();
    let django = dir.join("manage.py").exists();
    Some(App {
        image: "python:3.13-slim-bookworm".into(),
        install: Some(format!("python -m venv .forge-venv && .forge-venv/bin/pip install {}", if requirements.is_some() { "-r requirements.txt" } else { "." })),
        packages: Some(".forge-venv".into()),
        lock_files: vec![if requirements.is_some() { "requirements.txt" } else { "pyproject.toml" }.into()],
        run: format!("PATH=$PWD/.forge-venv/bin:$PATH {run}"),
        migrate: django.then(|| "PATH=$PWD/.forge-venv/bin:$PATH python manage.py migrate".into()),
        port,
        fixed_port: true,
        needs,
        ..Default::default()
    })
}

fn flag_port(command: &str) -> Option<u16> {
    let words: Vec<&str> = command.split_whitespace().collect();
    words.windows(2).find(|w| ["-p", "--port"].contains(&w[0])).and_then(|w| w[1].parse().ok()).or_else(|| words.iter().find_map(|w| w.strip_prefix("--port=").or_else(|| w.strip_prefix("PORT="))?.parse().ok()))
}

/// `process.env.PORT || 8080` in the file the app starts from.
fn entry_port(dir: &Path, package: &Value) -> Option<u16> {
    let main = package["main"].as_str().unwrap_or("index.js").to_string();
    [main.as_str(), "app.js", "server.js", "index.js", "src/index.ts", "src/main.ts", "src/server.ts", "src/index.js"].iter().find_map(|f| {
        let text = read(dir.join(f))?;
        number_after(&text, "env.PORT").or_else(|| number_after(&text, ".listen("))
    })
}

fn number_after(text: &str, mark: &str) -> Option<u16> {
    let rest = &text[text.find(mark)? + mark.len()..];
    let rest = rest.trim_start_matches([' ', '|', '?', '\'', '"', ')', ',']);
    rest.chars().take_while(char::is_ascii_digit).collect::<String>().parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_start_script_that_migrates_is_noticed_through_other_scripts() {
        let p = json!({"scripts": {"start": "npm run setup && node app.js", "setup": "npm run migrations", "migrations": "sequelize-cli db:migrate", "start:dev": "nodemon app.js", "predev": "prisma db push", "dev": "next dev"}});
        assert!(changes_database(&p, "start", 0));
        assert!(!changes_database(&p, "start:dev", 0));
        assert!(changes_database(&p, "dev", 0));
        let p = json!({"scripts": {"start": "yarn db:setup && node s.js", "db:setup": "prisma migrate deploy", "all": "concurrently \"npm:start\" \"vite\"", "dev": "vite dev", "build": "npm run db:setup", "web": "next build"}});
        assert!(["start", "all", "build"].iter().all(|s| changes_database(&p, s, 0)));
        assert!(!changes_database(&p, "dev", 0) && !changes_database(&p, "web", 0));
    }

    #[test]
    fn ports_are_read_from_flags_and_code() {
        assert_eq!(flag_port("next dev -p 3005"), Some(3005));
        assert_eq!(flag_port("vite --port=4000"), Some(4000));
        assert_eq!(number_after("const port = process.env.PORT || '8080';", "env.PORT"), Some(8080));
        assert_eq!(number_after("server: { port: 3000 }", "port:"), Some(3000));
        assert_eq!(number_after("app.listen(process.env.X)", ".listen("), None);
    }

    #[test]
    fn a_recipe_survives_a_round_trip() {
        let mut apps = BTreeMap::new();
        apps.insert("api".to_string(), App { dir: "api".into(), image: "node:24".into(), run: "npm run dev".into(), port: 3000, needs: vec!["redis".into()], migrate: Some("npm run tables".into()), migrate_by_agent: true, ..Default::default() });
        let text = recipe_text(&apps, &BTreeMap::new(), &[]).unwrap();
        // Whatever it says, its `migrate` counts as a stranger's.
        let dir = std::env::temp_dir().join(format!("forge-recipe-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(RECIPE), &text).unwrap();
        assert!(!text.contains("by_agent") && project(&dir).unwrap().apps["api"].migrate_by_agent);
        std::fs::remove_dir_all(&dir).unwrap();
        apps.get_mut("api").unwrap().migrate_by_agent = false;
        let back: Recipe = toml::from_str(&text).unwrap();
        assert_eq!(back.apps, apps);
        let buttons: BTreeMap<String, Button> = [
            ("Only the API".to_string(), Button { start: vec!["api".into()], commands: [("api".to_string(), "npm start".to_string())].into(), agent: true, ..Default::default() }),
            ("Build".to_string(), Button { app: Some("api".into()), command: Some("npm run build".into()), heavy: true, ..Default::default() }),
            ("Ship".to_string(), Button { app: Some("api".into()), command: Some("npm run ship".into()), risky: true, ..Default::default() }),
        ].into();
        let init = vec![Step { name: "Make the client".into(), app: "api".into(), command: "npm run gen".into(), makes: vec!["src/gen".into()], agent: true, ..Default::default() }];
        let text = recipe_text(&apps, &buttons, &init).unwrap();
        assert!(!text.contains("agent"), "who wrote a button is no business of the recipe: {text}");
        let back: Recipe = toml::from_str(&text).unwrap();
        assert!(back.buttons["Only the API"].commands["api"] == "npm start" && back.buttons["Build"] == buttons["Build"] && back.buttons["Ship"] == buttons["Ship"]);
        assert!(!text.contains("risky = false") && !text.contains("heavy = false") && text.contains("heavy = true"), "only what is so is written: {text}");
        assert!(!back.buttons["Only the API"].heavy && !back.init[0].risky);
    }

    #[test]
    fn scripts_become_things_to_press() {
        let dir = std::env::temp_dir().join(format!("forge-scripts-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("package.json"), json!({"packageManager": "pnpm@10.1.0", "scripts": {"start": "node s.js", "start:prod": "npm run migrate && next start -p 4100", "prestart": "x", "build": "next build", "postinstall": "x", "migrate": "prisma migrate deploy", "preview": "vite preview", "a b; rm": "x", "test": "jest"}}).to_string()).unwrap();
        let app = App { dir: ".".into(), run: "npx --yes pnpm@10 run start".into(), port: 3000, ..Default::default() };
        let all = scripts(&dir, &app);
        assert_eq!(all.iter().map(|s| (s.name.as_str(), s.serves)).collect::<Vec<_>>(), [("build", false), ("migrate", false), ("preview", true), ("start", true), ("start:prod", true), ("test", false)]);
        assert_eq!(all.iter().filter(|s| s.careful).map(|s| s.name.as_str()).collect::<Vec<_>>(), ["migrate", "start:prod"]);
        let p = json!({"scripts": {"env:push": "node env.js up", "ship": "npm run build && npm run out", "out": "aws s3 sync . s3://x --delete", "build": "tsc", "start:dev": "NODE_TLS_REJECT_UNAUTHORIZED=0 nodemon app.js"}});
        let careful = |p: &Value, name: &str| careful(p, name, false, 0);
        assert!(!careful(&p, "start:dev") && careful(&p, "env:push") && careful(&p, "ship") && !careful(&p, "build"));
        // npm runs these around a script by itself. Emptying the folder it builds into is no reason to ask.
        let p = json!({"scripts": {"build": "tsc", "postbuild": "aws s3 cp dist s3://x && npm run env:push", "env:push": "x", "web": "vite", "preweb": "npm run clean && rimraf ./dist", "clean": "rm -rf dist .next/", "docs": "x", "predocs": "rm -rf ../dist", "all": "concurrently \"npm:web\" 'npm:build'", "both": "(npm run build)&&echo", "App": "npm run env:push"}});
        assert!(careful(&p, "build") && !careful(&p, "web") && careful(&p, "docs") && careful(&p, "all") && careful(&p, "both") && careful(&p, "App"));
        // The usual ways to write that, and what is no build output.
        let before = |clean: &str| careful(&json!({"scripts": {"build": "tsc", "prebuild": clean, "clean": "rimraf dist lib"}}), "build");
        assert!(["rimraf lib", "npx rimraf dist", "npx --yes rimraf dist", "shx rm -rf dist", "rimraf dist/*", "rm -rf ./dist/*", "rimraf \"dist\"", "rimraf 'dist/**'", "rimraf --glob dist types", "rm -rf public/build", "npm run clean"].iter().all(|c| !before(c)));
        assert!(["rimraf src", "rimraf dist src", "rm -rf public", "rm -rf dist/../src", "rm -rf *", "rm -rf dist/;./x", "rm -rf library", "npx prune", "npm run clean && git push"].iter().all(|c| before(c)));
        assert!(all.iter().all(|s| s.risky == s.careful));
        assert!(risky(&dir, &app, "npm run migrate") && risky(&dir, &app, "git push --force") && !risky(&dir, &app, "npm run build") && !risky(&dir, &app, "npm test"));
        assert!(["sh -c 'npm run migrate'", "npx concurrently \"npm:migrate\"", "npm run build;npm run migrate", "(npm run migrate)"].iter().all(|c| risky(&dir, &app, c)));
        // A start changes the local database as a matter of course. What else can't be undone is risky there too.
        assert!(["npm run start:prod", "npx prisma migrate deploy && npm start", "npx prisma db push --accept-data-loss", "rm -rf .next && next dev", "npm install --force", "cargo run --release", "mvn clean spring-boot:run", "mkdir -p uploads && node s.js"].iter().all(|c| !risky_locally(&dir, &app, c)));
        assert!(["git push --force && npm start", "npx vercel deploy", "rm -rf .git", "rm -rf lib && node s.js", "npm run release", "rm -rf dist; rm -rf src"].iter().all(|c| risky_locally(&dir, &app, c)));
        assert_eq!(all[0].run, "npx --yes pnpm@10 run build");
        let (other, port) = with_command(&dir, &app, "npm run start:prod");
        assert!(other.run_changes_database && other.fixed_port && port == Some(4100));
        assert_eq!(with_command(&dir, &app, "npm run preview").1, Some(4173));
        // The usual command is known to migrate. A command that can't be read keeps that warning, a script that can be read doesn't.
        let app = App { run: "sh start.sh".into(), run_changes_database: true, ..app };
        assert!(with_command(&dir, &app, "sh other.sh").0.run_changes_database && !with_command(&dir, &app, "npm run start").0.run_changes_database);
        std::fs::remove_dir_all(&dir).unwrap();
    }
    #[test]
    fn a_seed_may_empty_the_local_database_but_not_the_folder() {
        let dir = std::env::temp_dir().join(format!("forge-seeds-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("package.json"), json!({"scripts": {"seed": "npm run db:clean && node seed.js", "db:clean": "node drop.js", "ship": "git push --force && rm -rf src", "fill": "npm run seed", "postfill": "npm run ship", "dev": "npm run clean && next dev", "clean": "rimraf dist lib"}}).to_string()).unwrap();
        let app = App { dir: ".".into(), ..Default::default() };
        assert!(["npm run seed", "npx prisma migrate deploy && npx prisma db seed", "npx prisma db push --force-reset", "npm run db:reset", "psql -c 'truncate users'", "npm run dev"].iter().all(|c| !risky_locally(&dir, &app, c)));
        // By its own words, or by those of the scripts it names.
        assert!(["rm -rf src", "npx rimraf .", "npm run seed && git push", "npm run deploy", "npm publish", "npm run ship", "npm run fill"].iter().all(|c| risky_locally(&dir, &app, c)));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
