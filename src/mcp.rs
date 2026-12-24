//! What coding agents can do. One call starts a project; Docker keeps it running after the agent is gone.
//! Agents see variable names only, and can't start protected environments.

use crate::docker::Docker;
use crate::model::{App, Button, Env, Seed, Step, Store, check_name, list, slug};
use crate::run::{self, Options};
use crate::{bypass, detect, helper, share};
use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::io::{BufRead, Write};

fn tools() -> Value {
    let text = |about: &str| json!({"type": "string", "description": about});
    let tool = |name: &str, about: &str, properties: Value, required: &[&str]| json!({"name": name, "description": about, "inputSchema": {"type": "object", "properties": properties, "required": required}});
    json!([
        tool("projects", "Projects, their apps and environments. Variable names only, never values.", json!({}), &[]),
        tool("add_project", "Detect the apps in a folder and add them. Leave `apps` out to see what is there first when there are many.", json!({"path": text("Absolute folder"), "apps": {"type": "array", "items": {"type": "string"}}}), &["path"]),
        tool("add_environment", "Create an environment with a name of the user's choice. Without variables, everything it needs runs locally.", json!({"project": text("Project"), "environment": text("Name")}), &["project", "environment"]),
        tool("task", "What the user asked you to do for a project by pressing a button in Forge.", json!({"project": text("Project")}), &["project"]),
        tool("scripts", "How a project can be run: each app's start command and port, the scripts of its package.json, and the buttons the user has. Look here before `set_button` or `set_app`.", json!({"project": text("Project")}), &["project"]),
        tool("set_button", "Give the user a button that does something with one press. Either `start`: apps that start together, such as one server, a group or everything, optionally with another start command than usual in `commands`. Or `app` and `command`: something that runs once and ends, such as a build, tests or a script you wrote. Replaces your button of the same name. Press it once to see that it works.", json!({
            "project": text("Project"), "name": text("Words on the button, short: Start website, Build, Reset demo data"), "about": text("One line for the user about what it does"),
            "start": {"type": "array", "items": {"type": "string"}, "description": "Apps to start"},
            "commands": {"type": "object", "additionalProperties": {"type": "string"}, "description": "Start command by app, only where it differs, for example {\"web\": \"npm run start:prod\"}"},
            "app": text("App whose code the command uses"), "command": text("Shell command that ends by itself. It runs without the user's own secrets"),
            "heavy": {"type": "boolean", "description": "It takes a lot of processor or memory, like a build or a test run: Forge limits it while the computer saves power or a game runs"},
            "risky": {"type": "boolean", "description": "It can do what can't be undone, like a deploy, a push or deleting data: the user confirms every run, and you can't press it unless they turned on bypass mode"},
        }), &["project", "name"]),
        tool("remove_button", "Remove a button that you made.", json!({"project": text("Project"), "name": text("Words on the button")}), &["project", "name"]),
        tool("press", "Do what a button does, as the user would. Returns the addresses, or the end of the output.", json!({"project": text("Project"), "name": text("Words on the button"), "environment": text("Environment; the running one, or the last one used, when left out")}), &["project", "name"]),
        tool("set_app", "Correct how an app is always started, when the detected way is wrong. Give only what changes. It counts from the next start. Commands that push, undo, delete or deploy are refused here too, and `migrate` runs without the user's own secrets.", json!({
            "project": text("Project"), "app": text("App"), "run": text("Start command, without migrations"), "install": text("Command that installs packages"), "migrate": text("Command that prepares the local database before a start; empty for none"),
            "port": {"type": "integer", "description": "Port it listens on"}, "fixed_port": {"type": "boolean", "description": "It ignores the PORT variable"},
            "needs": {"type": "array", "items": {"type": "string"}, "description": "Services such as postgres, redis, mysql, mongo, mail, opensearch, aws"}, "memory": text("Such as 4g"), "image": text("Docker image, such as node:24-bookworm-slim"),
        }), &["project", "app"]),
        tool("set_init", "Say what a fresh clone needs before its apps can start, beyond installing packages: generated code, a build of a shared package, a file made from a template. Forge runs the steps in this order before a start, when they never ran, when something they make is gone (after a clean-up) or when something they read has changed. The list replaces the steps you gave before. Not for migrations and seeds: `set_app` and `seed` do those. Not for secrets.", json!({
            "project": text("Project"), "steps": {"type": "array", "items": {"type": "object", "required": ["name", "app", "command"], "properties": {
                "name": text("What it does, short: Generate the API client"), "app": text("App whose code and packages it uses"), "command": text("Shell command that ends by itself and can run again without harm. It runs in the app's folder, without the user's own secrets"),
                "makes": {"type": "array", "items": {"type": "string"}, "description": "Files and folders it makes, relative to the app. Leave node_modules out"},
                "from": {"type": "array", "items": {"type": "string"}, "description": "Files it reads, relative to the app, for example a schema"},
                "heavy": {"type": "boolean", "description": "It takes a lot of processor or memory, like a build"},
                "risky": {"type": "boolean", "description": "It can do what can't be undone: the user has to say yes each time it runs"},
            }}},
        }), &["project", "steps"]),
        tool("run", "Run one shell command once with an app's code and packages, and get its output: tests, a build, a script. It runs without the user's own secrets and apart from anything real the environment is connected to. Commands that push, undo, delete or deploy are refused: ask the user, unless they turned on bypass mode.", json!({
            "project": text("Project"), "app": text("App whose code the command uses"), "command": text("Shell command that ends by itself"),
            "heavy": {"type": "boolean", "description": "It takes a lot of processor or memory: limited while the computer saves power or a game runs"},
            "limited": {"type": "boolean", "description": "Limit it in any case, to keep the computer free"},
        }), &["project", "app", "command"]),
        tool("run_init", "Run all set-up steps again and start the project, to check that they work.", json!({"project": text("Project"), "environment": text("Environment; the last one used when left out")}), &["project"]),
        tool("start", "Start a project in an environment, or switch to it. Returns addresses, or the error that matters. It keeps running after you finish: don't watch it.", json!({"project": text("Project"), "environment": text("Environment; the last one used when left out"), "apps": {"type": "array", "items": {"type": "string"}, "description": "Only these apps"}, "restart": {"type": "boolean"}}), &["project"]),
        tool("stop", "Stop a project. Local data stays.", json!({"project": text("Project")}), &["project"]),
        tool("status", "What is running and where.", json!({"project": text("Project")}), &["project"]),
        tool("logs", "Recent output of an app or service. By default only errors.", json!({"project": text("Project"), "part": text("App or service"), "all": {"type": "boolean"}, "lines": {"type": "integer"}}), &["project", "part"]),
        tool("seed", "Fill the running environment's local database. Give `app` and `command` once; later calls replay it. It runs without the user's own secrets, and never on a remote database. One that deletes files, pushes, publishes or deploys is refused.", json!({"project": text("Project"), "app": text("App whose code and variables the command uses"), "command": text("Shell command, for example: npm run seed")}), &["project"]),
        tool("share", "Give the user a link to a running app: `tailscale` for their own devices, `public` for anyone who has the link and its passcode, until it expires. Tell the user both. Only when the user asked to share.", json!({"project": text("Project"), "app": text("App"), "how": {"type": "string", "enum": ["tailscale", "public"]}, "with": {"type": "array", "items": {"type": "string"}, "description": "Other apps this one calls from the browser, such as its API"}, "minutes": {"type": "integer"}}), &["project", "app", "how"]),
        tool("bypass", "Whether the user turned on bypass mode, and for how long. Only the user can turn it on or off.", json!({}), &[]),
        tool("stop_sharing", "Close every link of a project.", json!({"project": text("Project")}), &["project"]),
    ])
}

fn run_tool(name: &str, a: &Value) -> Result<String> {
    let mut store = Store::open()?;
    if name != "projects" {
        share::close_expired(&mut store)?;
    }
    let get = |key: &str| a[key].as_str().with_context(|| format!("\"{key}\" is missing"));
    let names = |key: &str| a[key].as_array().into_iter().flatten().filter_map(|v| v.as_str().map(String::from)).collect::<Vec<_>>();
    let quiet = |_: &str| {};
    Ok(match name {
        "projects" => serde_json::to_string(
            &store.state.projects.iter().map(|(n, p)| json!({
                "project": n, "folder": p.root,
                "apps": p.apps.iter().map(|(n, a)| json!({"app": n, "run": a.run, "needs": a.needs})).collect::<Vec<_>>(),
                "environments": p.envs.iter().map(|(n, e)| json!({"environment": n, "protected": e.protected, "variables": p.apps.keys().map(|a| (a.clone(), json!(e.names(a)))).collect::<serde_json::Map<_, _>>()})).collect::<Vec<_>>(),
            })).collect::<Vec<_>>(),
        )?,
        "add_project" => {
            let (name, apps) = add_project(&mut store, &given_path(get("path")?), None, &names("apps"), true)?;
            format!("added {name}: {}", list(apps.iter()))
        }
        "add_environment" => {
            add_env(&mut store, get("project")?, get("environment")?)?;
            "created".into()
        }
        "start" => {
            let project = get("project")?;
            let env = match a["environment"].as_str() {
                Some(env) => env.to_string(),
                None => default_env(&store, project)?,
            };
            let options = Options { only: names("apps"), restart: a["restart"].as_bool().unwrap_or(false), ..Default::default() };
            serde_json::to_string(&run::start(&mut store, project, &env, &options, &quiet)?)?
        }
        "task" => helper::job(&store, get("project")?)?,
        "scripts" => {
            let p = store.project(get("project")?)?;
            serde_json::to_string(&json!({
                "apps": p.apps.iter().map(|(n, a)| json!({"app": n, "folder": a.dir, "start_command": a.run, "port": a.port, "needs": a.needs, "scripts": detect::scripts(&p.root, a)})).collect::<Vec<_>>(),
                "buttons": p.buttons,
                "init": p.init,
            }))?
        }
        "set_button" => {
            let of = |key: &str| a[key].as_str().map(str::trim).filter(|t| !t.is_empty()).map(String::from);
            let commands: BTreeMap<String, String> = a["commands"].as_object().into_iter().flatten().filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string()))).collect();
            let is = |key: &str| a[key].as_bool().unwrap_or(false);
            let button = Button { about: of("about").unwrap_or_default(), start: names("start"), commands, app: of("app"), command: of("command"), agent: true, heavy: is("heavy"), risky: is("risky") };
            set_button(&mut store, get("project")?, get("name")?, button, None)?;
            "saved, the user sees it now".into()
        }
        "set_init" => {
            let mut steps: Vec<Step> = serde_json::from_value(a["steps"].clone()).context("steps")?;
            let p = store.project(get("project")?)?;
            for step in &mut steps {
                step.agent = true;
                step.risky |= p.apps.get(&step.app).is_some_and(|a| detect::risky(&p.root, a, &step.command));
            }
            set_init(&mut store, get("project")?, steps)?;
            "saved, they run before the next start. Check them with run_init".into()
        }
        "run_init" => {
            let project = get("project")?;
            let env = match a["environment"].as_str() {
                Some(env) => env.to_string(),
                None => run::current(&store, project).or_else(|_| default_env(&store, project))?,
            };
            serde_json::to_string(&run_init(&mut store, project, &env, false, false, &quiet)?)?
        }
        "run" => {
            let (project, app, command) = (get("project")?, get("app")?, get("command")?.trim());
            let env = run::current(&store, project).or_else(|_| default_env(&store, project))?;
            let p = store.project(project)?;
            let known = p.apps.get(app).with_context(|| format!("{project} has no app \"{app}\". Known: {}", list(p.apps.keys())))?;
            if command.is_empty() {
                bail!("\"command\" is empty");
            }
            let looks_risky = detect::risky(&p.root, known, command);
            if bypass::agent_command(command, looks_risky, bypass::is_on(&store))? {
                bypass::note(&mut store, project, &format!("ran \"{command}\" in {app}, which may push, undo, delete or deploy"));
            }
            let task = run::Task { app, command, foreign: true, by_agent: true, confirmed: false, heavy: a["heavy"].as_bool().unwrap_or(false), limited: a["limited"].as_bool().unwrap_or(false) };
            match run::task(&mut store, project, &env, &task, &quiet)? {
                output if output.is_empty() => "done, without output".into(),
                output => output,
            }
        }
        "remove_button" => {
            remove_button(&mut store, get("project")?, get("name")?, true)?;
            "removed".into()
        }
        "press" => {
            let project = get("project")?;
            let env = match a["environment"].as_str() {
                Some(env) => env.to_string(),
                None => run::current(&store, project).or_else(|_| default_env(&store, project))?,
            };
            match press(&mut store, project, &env, get("name")?, Asked { by_agent: true, ..Default::default() }, &quiet)? {
                Value::String(output) if output.is_empty() => "done, without output".into(),
                Value::String(output) => output,
                status => status.to_string(),
            }
        }
        "set_app" => {
            set_app(&mut store, get("project")?, get("app")?, a)?;
            "saved, it counts from the next start".into()
        }
        "stop" => {
            run::stop(&mut store, get("project")?)?;
            "stopped".into()
        }
        "status" => serde_json::to_string(&run::status(&store, get("project")?)?)?,
        "logs" => run::logs(&store, get("project")?, get("part")?, a["lines"].as_u64().unwrap_or(40).min(400) as usize, !a["all"].as_bool().unwrap_or(false))?,
        "seed" => {
            let project = get("project")?;
            if let (Some(app), Some(command)) = (a["app"].as_str(), a["command"].as_str()) {
                let env = run::current(&store, project)?;
                let p = store.project(project)?;
                let known = p.apps.get(app).with_context(|| format!("{project} has no app \"{app}\""))?;
                if store.env(project, &env)?.protected {
                    bail!("{env} is protected, so only a person can change its seed");
                }
                // The run below writes it down when bypass mode lets it through.
                bypass::agent_command(command, detect::risky_locally(&p.root, known, command), bypass::is_on(&store))?;
                save_seed(&mut store, project, &env, app, command, true)?;
            }
            run::seed(&mut store, project, false, true)?
        }
        "share" => {
            let links = match get("how")? {
                "tailscale" => share::tailnet(&mut store, get("project")?, get("app")?, &names("with"), &quiet)?,
                "public" => share::public(&mut store, get("project")?, get("app")?, &names("with"), a["minutes"].as_u64().unwrap_or(60), &quiet)?,
                other => bail!("unknown way to share: {other}"),
            };
            links.iter().map(|(app, link)| format!("{app}: {link}")).collect::<Vec<_>>().join("\n")
        }
        "bypass" => {
            let now = bypass::status(&store);
            match now["until"].as_u64() {
                Some(until) => format!("bypass mode is on for about {} more: risky commands, buttons and set-up steps, presses in environments connected to real services, and your own commands with the environment's variables are allowed, and written down for the user. Protected environments, remote databases, public links to real data and variable values stay off limits.", bypass::length(until.saturating_sub(bypass::now()).div_ceil(60))),
                None => "bypass mode is off: risky work and presses in environments connected to real services wait for the user. Only the user can turn it on.".into(),
            }
        }
        "stop_sharing" => {
            share::close(&mut store, get("project")?)?;
            "closed".into()
        }
        other => bail!("unknown tool {other}"),
    })
}

/// A path as someone in WSL writes it (`/home/me/shop`), when the one Forge of this computer runs on Windows.
pub fn given_path(path: &str) -> std::path::PathBuf {
    if cfg!(windows) && path.starts_with('/') {
        let distribution = std::env::var("WSL_DISTRO_NAME").ok().or_else(|| crate::docker::distributions().into_iter().next());
        if let Some(distribution) = distribution {
            return match path.strip_prefix("/mnt/").and_then(|p| p.split_at_checked(1)).filter(|(_, rest)| rest.is_empty() || rest.starts_with('/')) {
                Some((drive, rest)) => format!("{}:{}\\", drive.to_uppercase(), rest.replace('/', "\\")).trim_end_matches('\\').to_string().into(),
                None => crate::docker::from_wsl(&distribution, path),
            };
        }
    }
    path.into()
}

/// Which Docker a new project gets.
fn place_for(store: &Store, path: &std::path::Path) -> Docker {
    if !cfg!(windows) {
        return Docker::Here;
    }
    match store.state.settings.run_in.as_str() {
        "windows" => return Docker::Here,
        place if place.starts_with("wsl:") => return Docker::named(place),
        _ => {}
    }
    let known = crate::docker::distributions();
    if let Some((d, _)) = crate::docker::wsl_path(path) {
        return Docker::Wsl(known.into_iter().find(|k| k.eq_ignore_ascii_case(&d)).unwrap_or(d));
    }
    if Docker::Here.run(&["version"]).is_ok() {
        return Docker::Here;
    }
    known.into_iter().next().map_or(Docker::Here, Docker::Wsl)
}

/// Shared by the window, the command line and agents. `by_agent`: an agent asks, and it can have written the forge.toml.
pub fn add_project(store: &mut Store, path: &std::path::Path, name: Option<&str>, only: &[String], by_agent: bool) -> Result<(String, Vec<String>)> {
    let path = &std::path::absolute(path)?;
    let d = place_for(store, path);
    let root = d.real_path(path)?;
    let name = name.map_or_else(|| slug(&root.file_name().unwrap_or_default().to_string_lossy()), String::from);
    check_name("project", &name)?;
    let mut found = detect::project(&root)?;
    let mut apps: std::collections::BTreeMap<String, App> = found.apps.clone();
    if only.is_empty() {
        if apps.len() > 6 {
            bail!("{} apps found: {}. Choose the ones you want.", apps.len(), list(apps.keys()));
        }
    } else {
        apps.extend(found.copies.clone());
        if let Some(missing) = only.iter().find(|a| !apps.contains_key(*a)) {
            bail!("no app \"{missing}\" in there. Found: {}", list(apps.keys()));
        }
        apps.retain(|n, _| only.contains(n));
    }
    if apps.is_empty() {
        bail!("no app found in {}. Describe it in a {} file.", root.display(), detect::RECIPE);
    }
    for (name, app) in &apps {
        check_name("app", name)?;
        check_recipe(&d, &root, app).with_context(|| name.clone())?;
    }
    let mut passed = Vec::new();
    if by_agent && root.join(detect::RECIPE).exists() {
        let known = store.state.projects.get(&name).map(|p| &p.apps);
        for (name, app) in &apps {
            passed.extend(start_commands(store, &root, name, app, known.and_then(|k| k.get(name)))?);
        }
    }
    let added = apps.keys().cloned().collect();
    store.change(|s, _| {
        if let Some(existing) = s.projects.get_mut(&name) {
            if existing.root != root {
                bail!("\"{name}\" is already another folder: {}. Choose another name.", existing.root.display());
            }
            remember_marks(existing);
            found.buttons.values_mut().for_each(|b| b.risky |= existing.marked.contains(&deed(b)));
            found.init.iter_mut().for_each(|s| s.risky |= was_risky(existing, s));
            if only.is_empty() {
                existing.apps = apps;
            } else {
                existing.apps.extend(apps);
            }
            // What someone set up here is worth more than what the file says.
            for (name, button) in found.buttons {
                existing.buttons.entry(name).or_insert(button);
            }
            // What a person made stays, also when its app isn't found any more.
            existing.buttons.retain(|name, b| !b.agent || b.check(name, &existing.apps).is_ok());
            for step in found.init {
                if !existing.init.iter().any(|s| s.name == step.name) {
                    existing.init.push(step);
                }
            }
            existing.init.retain(|s| !s.agent || s.check(&existing.apps).is_ok());
        } else {
            let mut buttons = found.buttons;
            buttons.retain(|name, b| b.check(name, &apps).is_ok());
            let init = found.init.into_iter().filter(|s| s.check(&apps).is_ok()).collect();
            s.projects.insert(name.clone(), crate::model::Project { root, apps, envs: Default::default(), last_env: None, tailnet: vec![], buttons, init, done: Default::default(), now: Default::default(), place: if d == Docker::Here { String::new() } else { d.name() }, limits: None, vaulted: Default::default(), marked: vec![] });
        }
        Ok(())
    })?;
    passed.iter().for_each(|what| bypass::note(store, &name, what));
    Ok((name, added))
}

/// Judges the commands of an app that an agent changes: they run at every start from then on, and the start command does
/// with the user's secrets. Gives what bypass mode let through, to write down.
fn start_commands(store: &Store, root: &std::path::Path, name: &str, app: &App, was: Option<&App>) -> Result<Vec<String>> {
    let new = [(Some(&app.run), was.map(|w| &w.run)), (app.install.as_ref(), was.and_then(|w| w.install.as_ref())), (app.migrate.as_ref(), was.and_then(|w| w.migrate.as_ref()))];
    let mut passed = Vec::new();
    for command in new.into_iter().filter(|(now, before)| now != before).filter_map(|(now, _)| now) {
        if bypass::agent_command(command, detect::risky_locally(root, app, command), bypass::is_on(store))? {
            passed.push(format!("made \"{command}\" a part of every start of {name}, which may push, undo, delete or deploy"));
        }
    }
    Ok(passed)
}

/// forge.toml can come from a stranger's repository, so it must not reach outside the project or steer Docker.
fn check_recipe(d: &Docker, root: &std::path::Path, app: &App) -> Result<()> {
    let base = app.base.as_deref().unwrap_or(&app.dir);
    for folder in [app.dir.as_str(), base] {
        if !d.real_path(&root.join(folder))?.starts_with(d.real_path(root)?) {
            bail!("{folder} is outside the project");
        }
    }
    let plain = |path: &str| std::path::Path::new(path).components().all(|c| matches!(c, std::path::Component::Normal(_)));
    if let Some(bad) = app.packages.iter().chain(&app.lock_files).find(|p| !plain(p) || p.contains(',')) {
        bail!("{bad} has to be a folder or file inside the app");
    }
    if app.image.is_empty() || app.image.starts_with('-') || app.image.contains(char::is_whitespace) {
        bail!("\"{}\" is not an image name", app.image);
    }
    if let Some(bad) = app.needs.iter().find(|n| crate::services::get(n).is_none()) {
        bail!("needs \"{bad}\", which Forge doesn't know. Known: {}", crate::services::ALL.iter().map(|s| s.key).collect::<Vec<_>>().join(", "));
    }
    if let Some(bad) = app.aws_profiles.iter().find(|p| !p.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))) {
        bail!("\"{bad}\" is not an AWS profile name");
    }
    Ok(())
}

pub fn add_env(store: &mut Store, project: &str, env: &str) -> Result<()> {
    check_name("environment", env)?;
    store.change(|s, _| {
        let p = s.projects.get_mut(project).with_context(|| format!("no project \"{project}\""))?;
        if p.envs.contains_key(env) {
            bail!("{project} already has an environment \"{env}\"");
        }
        p.envs.insert(env.into(), Env::new()?);
        Ok(())
    })
}

pub fn save_seed(store: &mut Store, project: &str, env: &str, app: &str, command: &str, agent: bool) -> Result<()> {
    if !store.project(project)?.apps.contains_key(app) {
        bail!("{project} has no app \"{app}\"");
    }
    store.change(|s, _| {
        let seed = &mut s.env_mut(project, env)?.seed;
        if let Some(theirs) = seed.as_ref().filter(|old| agent && !old.agent) {
            if theirs.app == app && theirs.command == command {
                return Ok(());
            }
            bail!("the user saved the seed of {env}: \"{}\" in {}. Run that one, or ask them to change it.", theirs.command, theirs.app);
        }
        *seed = Some(Seed { app: app.into(), command: command.into(), agent });
        Ok(())
    })
}

/// By the words of the commands it runs.
pub fn looks_risky(p: &crate::model::Project, b: &Button) -> bool {
    b.app.iter().zip(&b.command).chain(&b.commands).any(|(app, command)| p.apps.get(app).is_some_and(|a| detect::risky(&p.root, a, command)))
}

/// What a button does, whatever it is called and whoever made it.
fn deed(b: &Button) -> Button {
    Button { start: b.start.clone(), commands: b.commands.clone(), app: b.app.clone(), command: b.command.clone(), ..Default::default() }
}

fn step_deed(s: &Step) -> Button {
    Button { app: Some(s.app.clone()), command: Some(s.command.clone()), ..Default::default() }
}

/// Before buttons or steps change: what is marked as risky now stays known, also when an agent takes it away and saves
/// the same again.
fn remember_marks(p: &mut crate::model::Project) {
    let now: Vec<Button> = p.buttons.values().filter(|b| b.risky).map(deed).chain(p.init.iter().filter(|s| s.risky).map(step_deed)).collect();
    for deed in now {
        if !p.marked.contains(&deed) {
            p.marked.push(deed);
        }
    }
}

/// `instead_of`: the name the button had until now.
pub fn set_button(store: &mut Store, project: &str, name: &str, button: Button, instead_of: Option<&str>) -> Result<()> {
    let name = name.trim();
    store.change(|s, _| {
        let p = s.projects.get_mut(project).with_context(|| format!("no project \"{project}\""))?;
        button.check(name, &p.apps)?;
        let theirs = |n: &str| p.buttons.get(n).is_some_and(|b| !b.agent);
        if let Some(name) = [Some(name), instead_of].into_iter().flatten().find(|n| button.agent && theirs(n)) {
            bail!("the user made \"{name}\". Choose another name.");
        }
        let mut button = button;
        remember_marks(p);
        // What an agent makes is judged by its words too, however it was saved.
        // A mark it had stays, such as one of a forge.toml, whatever name it is saved under.
        button.risky |= button.agent && (looks_risky(p, &button) || p.marked.contains(&deed(&button)));
        if instead_of != Some(name) && !button.agent && p.buttons.contains_key(name) {
            bail!("there is a button \"{name}\" already");
        }
        if !button.agent && !button.risky {
            // A person says that it is harmless.
            p.marked.retain(|m| *m != deed(&button));
        }
        if let Some(old) = instead_of {
            p.buttons.remove(old);
        }
        if p.buttons.len() >= 60 {
            bail!("{project} has 60 buttons already. Remove some first.");
        }
        p.buttons.insert(name.into(), button);
        Ok(())
    })
}

pub fn remove_button(store: &mut Store, project: &str, name: &str, by_agent: bool) -> Result<()> {
    store.change(|s, _| {
        let p = s.projects.get_mut(project).with_context(|| format!("no project \"{project}\""))?;
        let button = p.buttons.get(name).with_context(|| format!("no button \"{name}\". There are: {}", list(p.buttons.keys())))?;
        if by_agent && !button.agent {
            bail!("the user made \"{name}\", so they have to remove it");
        }
        remember_marks(p);
        p.buttons.remove(name);
        Ok(())
    })
}

/// What the step does had a risky mark before, whatever its name.
fn was_risky(p: &crate::model::Project, step: &Step) -> bool {
    p.marked.contains(&step_deed(step))
}

/// The steps of an agent. Those a person wrote stay.
fn set_init(store: &mut Store, project: &str, steps: Vec<Step>) -> Result<()> {
    if steps.len() > 20 {
        bail!("20 steps at most. Put several into one script of the project.");
    }
    store.change(|s, _| {
        let p = s.projects.get_mut(project).with_context(|| format!("no project \"{project}\""))?;
        remember_marks(p);
        let mut all: Vec<Step> = p.init.iter().filter(|s| !s.agent).cloned().collect();
        for mut step in steps {
            step.check(&p.apps)?;
            step.risky |= was_risky(p, &step);
            if all.iter().any(|s| s.name == step.name) {
                bail!("there is a step \"{}\" already. Choose another name.", step.name);
            }
            all.push(step);
        }
        p.done.retain(|name, _| all.iter().any(|s| s.name == *name));
        p.init = all;
        Ok(())
    })
}

/// One step, at the place of `instead_of` or at the end.
pub fn set_step(store: &mut Store, project: &str, mut step: Step, instead_of: Option<&str>) -> Result<()> {
    store.change(|s, _| {
        let p = s.projects.get_mut(project).with_context(|| format!("no project \"{project}\""))?;
        step.check(&p.apps)?;
        let old = instead_of.and_then(|old| p.init.iter().position(|s| s.name == old));
        if let Some(theirs) = old.map(|i| &p.init[i]).filter(|o| step.agent && !o.agent) {
            bail!("the user made \"{}\". Choose another name.", theirs.name);
        }
        remember_marks(p);
        step.risky |= step.agent && (was_risky(p, &step) || p.apps.get(&step.app).is_some_and(|a| detect::risky(&p.root, a, &step.command)));
        if !step.agent && !step.risky {
            p.marked.retain(|m| *m != step_deed(&step));
        }
        if let Some(other) = p.init.iter().position(|s| s.name == step.name).filter(|i| Some(*i) != old) {
            if !(step.agent && p.init[other].agent) {
                bail!("there is a step \"{}\" already", step.name);
            }
            p.init[other] = step;
            return Ok(());
        }
        match old {
            Some(i) => p.init[i] = step,
            None if p.init.len() >= 20 => bail!("{project} has 20 steps already"),
            None => p.init.push(step),
        }
        Ok(())
    })
}

pub fn remove_step(store: &mut Store, project: &str, name: &str, by_agent: bool) -> Result<()> {
    store.change(|s, _| {
        let p = s.projects.get_mut(project).with_context(|| format!("no project \"{project}\""))?;
        let i = p.init.iter().position(|s| s.name == name).with_context(|| format!("no step \"{name}\". There are: {}", list(p.init.iter().map(|s| &s.name))))?;
        if by_agent && !p.init[i].agent {
            bail!("the user made \"{name}\", so they have to remove it");
        }
        remember_marks(p);
        p.init.remove(i);
        p.done.remove(name);
        Ok(())
    })
}

/// Does all set-up steps again and starts the project. `sure`: a person said yes to the risky ones.
pub fn run_init(store: &mut Store, project: &str, env: &str, confirmed: bool, sure: bool, say: run::Say) -> Result<run::Status> {
    if store.project(project)?.init.is_empty() {
        bail!("{project} has no set-up steps");
    }
    if store.env(project, env)?.protected && !confirmed {
        bail!("{env} is protected, so a person has to do this");
    }
    store.change(|s, _| Ok(s.projects.get_mut(project).map(|p| p.done.clear())))?;
    run::start(store, project, env, &Options { confirmed, restart: true, sure, ..Default::default() }, say)
}

/// Who asks for a press, and what a person agreed to.
#[derive(Default, Clone, Copy)]
pub struct Asked {
    pub by_agent: bool,
    /// A person agreed to it in a protected environment.
    pub confirmed: bool,
    /// A person said yes to a risky command, this time.
    pub sure: bool,
    /// Limited in any case.
    pub limited: bool,
}

impl Asked {
    /// Risky commands need a person's yes every time, and never run for an agent unless bypass mode is on. Then it is
    /// written down. The start does the same for the risky set-up steps.
    fn allows(self, store: &mut Store, project: &str, what: &str, risky: bool) -> Result<()> {
        let bypass = self.by_agent && bypass::is_on(store);
        if bypass::risky(what, risky, self.by_agent, self.sure, bypass)? {
            bypass::note(store, project, &format!("pressed \"{what}\", which is risky"));
        }
        Ok(())
    }
}

/// Does what a button does. Answers with what runs then, or with the end of the command's output.
pub fn press(store: &mut Store, project: &str, env: &str, name: &str, asked: Asked, say: run::Say) -> Result<Value> {
    let p = store.project(project)?;
    let b = p.buttons.get(name).with_context(|| format!("no button \"{name}\". There are: {}", list(p.buttons.keys())))?.clone();
    asked.allows(store, project, name, run::risky_button(p, &b))?;
    let Asked { by_agent, confirmed, sure, limited } = asked;
    match (&b.app, &b.command) {
        (Some(app), Some(command)) => Ok(json!(run::task(store, project, env, &run::Task { app, command, foreign: b.agent, by_agent, confirmed, heavy: b.heavy, limited }, say)?)),
        _ => Ok(serde_json::to_value(run::start(store, project, env, &Options { only: b.start, commands: b.commands, confirmed, restart: false, heavy: b.heavy, limited, sure }, say)?)?),
    }
}

/// The same for a script of an app's package.json that has no button of its own.
pub fn press_script(store: &mut Store, project: &str, env: &str, app: &str, script: &str, asked: Asked, say: run::Say) -> Result<Value> {
    let p = store.project(project)?;
    let known = detect::scripts(&p.root, p.apps.get(app).with_context(|| format!("no app \"{app}\""))?);
    let script = known.into_iter().find(|s| s.name == script).with_context(|| format!("{app} has no script \"{script}\""))?;
    asked.allows(store, project, &script.name, script.risky)?;
    let Asked { by_agent, confirmed, sure, limited } = asked;
    if script.serves {
        let options = Options { only: vec![app.into()], commands: [(app.to_string(), script.run)].into(), confirmed, limited, sure, ..Default::default() };
        return Ok(serde_json::to_value(run::start(store, project, env, &options, say)?)?);
    }
    Ok(json!(run::task(store, project, env, &run::Task { app, command: &script.run, foreign: by_agent, by_agent, confirmed, heavy: false, limited }, say)?))
}

/// Changes how an app is always started. Everything that is left out stays.
fn set_app(store: &mut Store, project: &str, name: &str, a: &Value) -> Result<()> {
    let p = store.project(project)?;
    let mut app = p.apps.get(name).with_context(|| format!("{project} has no app \"{name}\". Known: {}", list(p.apps.keys())))?.clone();
    let was = app.clone();
    let of = |key: &str| a[key].as_str().map(|t| t.trim().to_string());
    if let Some(run) = of("run") {
        if run.is_empty() {
            bail!("an app needs a start command");
        }
        app = detect::with_command(&p.root, &app, &run).0;
    }
    if let Some(image) = of("image") {
        app.image = image;
    }
    for (key, field) in [("install", &mut app.install), ("migrate", &mut app.migrate), ("memory", &mut app.memory)] {
        if let Some(text) = of(key) {
            *field = Some(text).filter(|t| !t.is_empty());
        }
    }
    if !a["port"].is_null() {
        app.port = a["port"].as_u64().and_then(|p| u16::try_from(p).ok()).filter(|p| *p > 0).context("port: a number from 1 to 65535")?;
    }
    if let Some(fixed) = a["fixed_port"].as_bool() {
        app.fixed_port = fixed;
    }
    if let Some(needs) = a["needs"].as_array() {
        app.needs = needs.iter().filter_map(|n| n.as_str().map(String::from)).collect();
    }
    if let Some(memory) = &app.memory {
        crate::model::check_memory(memory)?;
    }
    check_recipe(&store.docker(project)?, &p.root, &app)?;
    if app.migrate != was.migrate {
        app.migrate_by_agent = app.migrate.is_some();
    }
    let passed = start_commands(store, &p.root, name, &app, Some(&was))?;
    store.change(|s, _| {
        s.projects.get_mut(project).context("project")?.apps.insert(name.into(), app);
        Ok(())
    })?;
    passed.iter().for_each(|what| bypass::note(store, project, what));
    Ok(())
}

pub fn default_env(store: &Store, project: &str) -> Result<String> {
    let p = store.project(project)?;
    if let Some(env) = p.last_env.as_ref().filter(|e| p.envs.contains_key(*e)) {
        return Ok(env.clone());
    }
    match p.envs.len() {
        1 => Ok(p.envs.keys().next().cloned().unwrap_or_default()),
        0 => bail!("{project} has no environment yet. Create one: forge env add {project} <name>"),
        _ => bail!("which environment? {}", list(p.envs.keys())),
    }
}

/// Answers requests on standard input, one JSON message per line.
pub fn serve() -> Result<()> {
    let mut out = std::io::stdout();
    for line in std::io::stdin().lock().lines() {
        let line = line?;
        let Ok(request) = serde_json::from_str::<Value>(&line) else { continue };
        let Some(id) = request.get("id").filter(|i| !i.is_null()) else { continue };
        let answer = match request["method"].as_str().unwrap_or_default() {
            "initialize" => Ok(json!({"protocolVersion": request["params"]["protocolVersion"].as_str().unwrap_or("2025-06-18"), "capabilities": {"tools": {}}, "serverInfo": {"name": "forge", "version": env!("CARGO_PKG_VERSION")}})),
            "ping" => Ok(json!({})),
            "tools/list" => Ok(json!({"tools": tools()})),
            "tools/call" => {
                let result = run_tool(request["params"]["name"].as_str().unwrap_or_default(), &request["params"]["arguments"]);
                let failed = result.is_err();
                let text = result.unwrap_or_else(|e| format!("{e:#}"));
                Ok(json!({"content": [{"type": "text", "text": text}], "isError": failed}))
            }
            other => Err(json!({"code": -32601, "message": format!("unknown method {other}")})),
        };
        let message = match answer {
            Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
            Err(error) => json!({"jsonrpc": "2.0", "id": id, "error": error}),
        };
        writeln!(out, "{message}")?;
        out.flush()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agents_may_look_at_bypass_mode_but_never_turn_it_on() {
        let all = tools();
        let names: Vec<&str> = all.as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
        assert!(names.contains(&"bypass"));
        assert!(all.as_array().unwrap().iter().find(|t| t["name"] == "bypass").unwrap()["inputSchema"]["properties"].as_object().unwrap().is_empty());
        assert!(!names.iter().any(|n| n.contains("bypass") && *n != "bypass"));
    }

    #[test]
    fn a_strangers_recipe_can_not_leave_its_folder() {
        let root = std::env::temp_dir();
        let app = |dir: &str, packages: &str, image: &str| App { dir: dir.into(), packages: Some(packages.into()), image: image.into(), ..Default::default() };
        assert!(check_recipe(&Docker::Here, &root, &app(".", "node_modules", "node:24")).is_ok());
        assert!(check_recipe(&Docker::Here, &root, &app("..", "node_modules", "node:24")).is_err());
        assert!(check_recipe(&Docker::Here, &root, &app(".", "../x", "node:24")).is_err());
        assert!(check_recipe(&Docker::Here, &root, &app(".", "/x", "node:24")).is_err());
        assert!(check_recipe(&Docker::Here, &root, &app(".", "node_modules", "--privileged")).is_err());
    }
    /// A store with one project "shop", whose folder has this package.json.
    fn shop(name: &str, scripts: Value, project: Value) -> Store {
        let dir = std::env::temp_dir().join(format!("forge-mcp-{name}-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(dir.join("shop")).unwrap();
        std::fs::write(dir.join("shop/package.json"), json!({"scripts": scripts}).to_string()).unwrap();
        let mut project = project;
        project["root"] = json!(dir.join("shop").canonicalize().unwrap());
        let state = json!({"projects": {"shop": project}});
        std::fs::write(dir.join("state.json"), state.to_string()).unwrap();
        Store { dir, state: serde_json::from_value(state).unwrap(), vault: crate::vault::Vault::with_key(&"07".repeat(32)).unwrap() }
    }

    #[test]
    fn adding_again_keeps_what_a_person_made() {
        let app = |dir: &str| json!({"dir": dir, "run": "npm run dev", "image": "node:24"});
        let mut s = shop("again", json!({"dev": "node s.js"}), json!({"apps": {"shop": app("."), "old": app("old")},
            "buttons": {"Mine": {"app": "old", "command": "npm test"}, "Theirs": {"app": "old", "command": "npm test", "agent": true}},
            "init": [{"name": "Mine", "app": "old", "command": "x"}, {"name": "Theirs", "app": "old", "command": "x", "agent": true}]}));
        let root = s.project("shop").unwrap().root.clone();
        // Only some apps: the others stay, with all there is for them.
        add_project(&mut s, &root, None, &["shop".into()], false).unwrap();
        let p = s.project("shop").unwrap();
        assert_eq!((p.apps.len(), p.buttons.len(), p.init.len()), (2, 2, 2));
        // A full look: an app that is gone goes, and what a person made for it stays.
        add_project(&mut s, &root, None, &[], false).unwrap();
        let p = s.project("shop").unwrap();
        assert_eq!(p.apps.keys().collect::<Vec<_>>(), ["shop"]);
        assert!(p.buttons.keys().eq(["Mine"]) && p.init.iter().map(|s| &s.name).eq(["Mine"]));
        std::fs::remove_dir_all(&s.dir).unwrap();
    }

    #[test]
    fn an_agents_seed_never_takes_the_place_of_a_persons() {
        let mut s = shop("seed", json!({}), json!({"apps": {"api": {"dir": ".", "run": "npm start"}}, "envs": {"dev": {"id": "aa"}}}));
        let saved = |s: &Store| s.env("shop", "dev").unwrap().seed.as_ref().map(|s| (s.command.clone(), s.agent)).unwrap();
        save_seed(&mut s, "shop", "dev", "api", "npm run a", true).unwrap();
        save_seed(&mut s, "shop", "dev", "api", "npm run b", true).unwrap();
        save_seed(&mut s, "shop", "dev", "api", "npm run mine", false).unwrap();
        assert!(save_seed(&mut s, "shop", "dev", "api", "npm run c", true).unwrap_err().to_string().contains("npm run mine"));
        save_seed(&mut s, "shop", "dev", "api", "npm run mine", true).unwrap();
        assert_eq!(saved(&s), ("npm run mine".into(), false));
        std::fs::remove_dir_all(&s.dir).unwrap();
    }

    #[test]
    fn an_agent_makes_no_risky_command_a_part_of_every_start() {
        let mut s = shop("app", json!({"dev": "node s.js", "ship": "vercel deploy", "start:prod": "prisma migrate deploy && node s.js"}), json!({"apps": {"api": {"dir": ".", "run": "npm run ship", "image": "node:24", "migrate": "npm run ship"}}}));
        for change in [json!({"run": "git push && npm run dev"}), json!({"install": "npm run 'ship'"}), json!({"migrate": "npm run ship -- now"})] {
            assert!(set_app(&mut s, "shop", "api", &change).unwrap_err().to_string().contains("the user has to run it"), "{change}");
        }
        // What is so already isn't judged again, and who wrote it stays.
        set_app(&mut s, "shop", "api", &json!({"port": 4000, "run": "npm run ship", "migrate": "npm run ship"})).unwrap();
        assert!(!s.project("shop").unwrap().apps["api"].migrate_by_agent);
        set_app(&mut s, "shop", "api", &json!({"run": "npm run start:prod", "migrate": "npx prisma db push"})).unwrap();
        assert!(s.project("shop").unwrap().apps["api"].migrate_by_agent);
        set_app(&mut s, "shop", "api", &json!({"migrate": ""})).unwrap();
        assert!(!s.project("shop").unwrap().apps["api"].migrate_by_agent);
        bypass::set(&mut s, Some(60), "a test").unwrap();
        set_app(&mut s, "shop", "api", &json!({"run": "npm run ship"})).unwrap();
        assert!(s.state.activity.last().unwrap().what.contains("npm run ship"));
        bypass::set(&mut s, None, "a test").unwrap();
        // The other way there: a forge.toml that the agent wrote. A person who adds it gets no question.
        let root = s.project("shop").unwrap().root.clone();
        let recipe = |run: &str| std::fs::write(root.join(detect::RECIPE), format!("[apps.api]\ndir = \".\"\nimage = \"node:24\"\nrun = \"{run}\"\n")).unwrap();
        recipe("git push --force && npm start");
        assert!(add_project(&mut s, &root, None, &[], true).unwrap_err().to_string().contains("the user has to run it"));
        assert_eq!(s.project("shop").unwrap().apps["api"].run, "npm run ship");
        add_project(&mut s, &root, None, &[], false).unwrap();
        // What is so already, and an ordinary command.
        add_project(&mut s, &root, None, &[], true).unwrap();
        recipe("npm run dev");
        add_project(&mut s, &root, None, &[], true).unwrap();
        assert_eq!(s.project("shop").unwrap().apps["api"].run, "npm run dev");
        std::fs::remove_dir_all(&s.dir).unwrap();
    }

    #[test]
    fn a_risky_mark_stays_and_is_looked_at_again() {
        let mut s = shop("marks", json!({"out": "node out.js", "build": "tsc"}), json!({"apps": {"api": {"dir": ".", "run": "npm start"}}, "envs": {"dev": {"id": "aa"}},
            "buttons": {"Out": {"app": "api", "command": "npm run out", "agent": true, "risky": true}},
            "init": [{"name": "Out", "app": "api", "command": "npm run out", "agent": true, "risky": true}]}));
        let button = |command: &str| Button { app: Some("api".into()), command: Some(command.into()), agent: true, ..Default::default() };
        let step = |name: &str| Step { name: name.into(), app: "api".into(), command: "npm run out".into(), agent: true, ..Default::default() };
        for name in ["Out", "Other"] {
            set_button(&mut s, "shop", name, button("npm run out"), None).unwrap();
            set_init(&mut s, "shop", vec![step(name)]).unwrap();
            let p = s.project("shop").unwrap();
            assert!(p.buttons[name].risky && p.init[0].risky);
        }
        set_step(&mut s, "shop", step("Out"), Some("Other")).unwrap();
        assert!(s.project("shop").unwrap().init[0].risky);
        // Taken away, or made to do something else, and then saved again.
        set_button(&mut s, "shop", "Out", button("npm test"), None).unwrap();
        remove_button(&mut s, "shop", "Other", true).unwrap();
        set_button(&mut s, "shop", "Out", button("npm run out"), None).unwrap();
        set_init(&mut s, "shop", vec![]).unwrap();
        set_init(&mut s, "shop", vec![step("Out")]).unwrap();
        let p = s.project("shop").unwrap();
        assert!(p.buttons["Out"].risky && p.init[0].risky);
        // A person can say that it is harmless.
        set_button(&mut s, "shop", "Out", Button { agent: false, ..button("npm run out") }, Some("Out")).unwrap();
        remove_step(&mut s, "shop", "Out", false).unwrap();
        set_button(&mut s, "shop", "Mine", Button { agent: false, ..button("npm run out") }, None).unwrap();
        set_button(&mut s, "shop", "Agents", button("npm run out"), None).unwrap();
        assert!(!s.project("shop").unwrap().buttons["Agents"].risky);
        // Saved as harmless. Then the script changes.
        set_button(&mut s, "shop", "Build", button("npm run build"), None).unwrap();
        assert!(!s.project("shop").unwrap().buttons["Build"].risky);
        std::fs::write(s.project("shop").unwrap().root.join("package.json"), r#"{"scripts": {"build": "tsc && git push"}}"#).unwrap();
        let asked = Asked { by_agent: true, ..Default::default() };
        assert!(press(&mut s, "shop", "dev", "Build", asked, &|_| {}).unwrap_err().to_string().contains("is risky"));
        std::fs::remove_dir_all(&s.dir).unwrap();
    }
}
