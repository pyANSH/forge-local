//! What coding agents can do. One call starts a project; Docker keeps it running after the agent is gone.
//! Agents see variable names only, and can't start protected environments.

use crate::docker::Docker;
use crate::model::{App, Button, Env, Seed, Step, Store, check_name, list, slug};
use crate::run::{self, Options};
use crate::{detect, helper, share};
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
        }), &["project", "name"]),
        tool("remove_button", "Remove a button that you made.", json!({"project": text("Project"), "name": text("Words on the button")}), &["project", "name"]),
        tool("press", "Do what a button does, as the user would. Returns the addresses, or the end of the output.", json!({"project": text("Project"), "name": text("Words on the button"), "environment": text("Environment; the running one, or the last one used, when left out")}), &["project", "name"]),
        tool("set_app", "Correct how an app is always started, when the detected way is wrong. Give only what changes. It counts from the next start.", json!({
            "project": text("Project"), "app": text("App"), "run": text("Start command, without migrations"), "install": text("Command that installs packages"), "migrate": text("Command that prepares the local database before a start; empty for none"),
            "port": {"type": "integer", "description": "Port it listens on"}, "fixed_port": {"type": "boolean", "description": "It ignores the PORT variable"},
            "needs": {"type": "array", "items": {"type": "string"}, "description": "Services such as postgres, redis, mysql, mongo, mail, opensearch, aws"}, "memory": text("Such as 4g"), "image": text("Docker image, such as node:24-bookworm-slim"),
        }), &["project", "app"]),
        tool("set_init", "Say what a fresh clone needs before its apps can start, beyond installing packages: generated code, a build of a shared package, a file made from a template. Forge runs the steps in this order before a start, when they never ran, when something they make is gone (after a clean-up) or when something they read has changed. The list replaces the steps you gave before. Not for migrations and seeds: `set_app` and `seed` do those. Not for secrets.", json!({
            "project": text("Project"), "steps": {"type": "array", "items": {"type": "object", "required": ["name", "app", "command"], "properties": {
                "name": text("What it does, short: Generate the API client"), "app": text("App whose code and packages it uses"), "command": text("Shell command that ends by itself and can run again without harm. It runs in the app's folder, without the user's own secrets"),
                "makes": {"type": "array", "items": {"type": "string"}, "description": "Files and folders it makes, relative to the app. Leave node_modules out"},
                "from": {"type": "array", "items": {"type": "string"}, "description": "Files it reads, relative to the app, for example a schema"},
            }}},
        }), &["project", "steps"]),
        tool("run_init", "Run all set-up steps again and start the project, to check that they work.", json!({"project": text("Project"), "environment": text("Environment; the last one used when left out")}), &["project"]),
        tool("start", "Start a project in an environment, or switch to it. Returns addresses, or the error that matters. It keeps running after you finish: don't watch it.", json!({"project": text("Project"), "environment": text("Environment; the last one used when left out"), "apps": {"type": "array", "items": {"type": "string"}, "description": "Only these apps"}, "restart": {"type": "boolean"}}), &["project"]),
        tool("stop", "Stop a project. Local data stays.", json!({"project": text("Project")}), &["project"]),
        tool("status", "What is running and where.", json!({"project": text("Project")}), &["project"]),
        tool("logs", "Recent output of an app or service. By default only errors.", json!({"project": text("Project"), "part": text("App or service"), "all": {"type": "boolean"}, "lines": {"type": "integer"}}), &["project", "part"]),
        tool("seed", "Fill the running environment's local database. Give `app` and `command` once; later calls replay it. It runs without the user's own secrets, and never on a remote database.", json!({"project": text("Project"), "app": text("App whose code and variables the command uses"), "command": text("Shell command, for example: npm run seed")}), &["project"]),
        tool("share", "Give the user a link to a running app: `tailscale` for their own devices, `public` for anyone who has the link and its passcode, until it expires. Tell the user both. Only when the user asked to share.", json!({"project": text("Project"), "app": text("App"), "how": {"type": "string", "enum": ["tailscale", "public"]}, "with": {"type": "array", "items": {"type": "string"}, "description": "Other apps this one calls from the browser, such as its API"}, "minutes": {"type": "integer"}}), &["project", "app", "how"]),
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
            let (name, apps) = add_project(&mut store, &given_path(get("path")?), None, &names("apps"))?;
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
            let button = Button { about: of("about").unwrap_or_default(), start: names("start"), commands, app: of("app"), command: of("command"), agent: true };
            set_button(&mut store, get("project")?, get("name")?, button, None)?;
            "saved, the user sees it now".into()
        }
        "set_init" => {
            let mut steps: Vec<Step> = serde_json::from_value(a["steps"].clone()).context("steps")?;
            steps.iter_mut().for_each(|s| s.agent = true);
            set_init(&mut store, get("project")?, steps)?;
            "saved, they run before the next start. Check them with run_init".into()
        }
        "run_init" => {
            let project = get("project")?;
            let env = match a["environment"].as_str() {
                Some(env) => env.to_string(),
                None => run::current(&store, project).or_else(|_| default_env(&store, project))?,
            };
            serde_json::to_string(&run_init(&mut store, project, &env, false, &quiet)?)?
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
            match press(&mut store, project, &env, get("name")?, true, false, &quiet)? {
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
                if store.env(project, &env)?.protected {
                    bail!("{env} is protected, so only a person can change its seed");
                }
                save_seed(&mut store, project, &env, app, command, true)?;
            }
            run::seed(&mut store, project, false)?
        }
        "share" => {
            let links = match get("how")? {
                "tailscale" => share::tailnet(&mut store, get("project")?, get("app")?, &names("with"), &quiet)?,
                "public" => share::public(&mut store, get("project")?, get("app")?, &names("with"), a["minutes"].as_u64().unwrap_or(60), &quiet)?,
                other => bail!("unknown way to share: {other}"),
            };
            links.iter().map(|(app, link)| format!("{app}: {link}")).collect::<Vec<_>>().join("\n")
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

/// Shared by the window, the command line and agents.
pub fn add_project(store: &mut Store, path: &std::path::Path, name: Option<&str>, only: &[String]) -> Result<(String, Vec<String>)> {
    let path = &std::path::absolute(path)?;
    let d = place_for(store, path);
    let root = d.real_path(path)?;
    let name = name.map_or_else(|| slug(&root.file_name().unwrap_or_default().to_string_lossy()), String::from);
    check_name("project", &name)?;
    let found = detect::project(&root)?;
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
    let added = apps.keys().cloned().collect();
    store.change(|s, _| {
        if let Some(existing) = s.projects.get_mut(&name) {
            if existing.root != root {
                bail!("\"{name}\" is already another folder: {}. Choose another name.", existing.root.display());
            }
            existing.apps = apps;
            // What someone set up here is worth more than what the file says.
            for (name, button) in found.buttons {
                existing.buttons.entry(name).or_insert(button);
            }
            existing.buttons.retain(|name, b| b.check(name, &existing.apps).is_ok());
            for step in found.init {
                if !existing.init.iter().any(|s| s.name == step.name) {
                    existing.init.push(step);
                }
            }
            existing.init.retain(|s| s.check(&existing.apps).is_ok());
        } else {
            let mut buttons = found.buttons;
            buttons.retain(|name, b| b.check(name, &apps).is_ok());
            let init = found.init.into_iter().filter(|s| s.check(&apps).is_ok()).collect();
            s.projects.insert(name.clone(), crate::model::Project { root, apps, envs: Default::default(), last_env: None, tailnet: vec![], buttons, init, done: Default::default(), now: Default::default(), place: if d == Docker::Here { String::new() } else { d.name() } });
        }
        Ok(())
    })?;
    Ok((name, added))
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
        s.env_mut(project, env)?.seed = Some(Seed { app: app.into(), command: command.into(), agent });
        Ok(())
    })
}

/// `instead_of`: the name the button had until now.
pub fn set_button(store: &mut Store, project: &str, name: &str, button: Button, instead_of: Option<&str>) -> Result<()> {
    let name = name.trim();
    store.change(|s, _| {
        let p = s.projects.get_mut(project).with_context(|| format!("no project \"{project}\""))?;
        button.check(name, &p.apps)?;
        if button.agent && p.buttons.get(name).is_some_and(|b| !b.agent) {
            bail!("the user made \"{name}\". Choose another name.");
        }
        if instead_of != Some(name) && !button.agent && p.buttons.contains_key(name) {
            bail!("there is a button \"{name}\" already");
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
        p.buttons.remove(name);
        Ok(())
    })
}

/// The steps of an agent. Those a person wrote stay.
fn set_init(store: &mut Store, project: &str, steps: Vec<Step>) -> Result<()> {
    if steps.len() > 20 {
        bail!("20 steps at most. Put several into one script of the project.");
    }
    store.change(|s, _| {
        let p = s.projects.get_mut(project).with_context(|| format!("no project \"{project}\""))?;
        let mut all: Vec<Step> = p.init.drain(..).filter(|s| !s.agent).collect();
        for step in steps {
            step.check(&p.apps)?;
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
pub fn set_step(store: &mut Store, project: &str, step: Step, instead_of: Option<&str>) -> Result<()> {
    store.change(|s, _| {
        let p = s.projects.get_mut(project).with_context(|| format!("no project \"{project}\""))?;
        step.check(&p.apps)?;
        let old = instead_of.and_then(|old| p.init.iter().position(|s| s.name == old));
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
        p.init.remove(i);
        p.done.remove(name);
        Ok(())
    })
}

/// Does all set-up steps again and starts the project.
pub fn run_init(store: &mut Store, project: &str, env: &str, confirmed: bool, say: run::Say) -> Result<run::Status> {
    if store.project(project)?.init.is_empty() {
        bail!("{project} has no set-up steps");
    }
    if store.env(project, env)?.protected && !confirmed {
        bail!("{env} is protected, so a person has to do this");
    }
    store.change(|s, _| Ok(s.projects.get_mut(project).map(|p| p.done.clear())))?;
    run::start(store, project, env, &Options { confirmed, restart: true, ..Default::default() }, say)
}

/// Does what a button does. Answers with what runs then, or with the end of the command's output.
pub fn press(store: &mut Store, project: &str, env: &str, name: &str, by_agent: bool, confirmed: bool, say: run::Say) -> Result<Value> {
    let p = store.project(project)?;
    let b = p.buttons.get(name).with_context(|| format!("no button \"{name}\". There are: {}", list(p.buttons.keys())))?.clone();
    match (&b.app, &b.command) {
        (Some(app), Some(command)) => Ok(json!(run::task(store, project, env, &run::Task { app, command, foreign: b.agent, by_agent, confirmed }, say)?)),
        _ => Ok(serde_json::to_value(run::start(store, project, env, &Options { only: b.start, commands: b.commands, confirmed, restart: false }, say)?)?),
    }
}

/// The same for a script of an app's package.json that has no button of its own.
#[allow(clippy::too_many_arguments)]
pub fn press_script(store: &mut Store, project: &str, env: &str, app: &str, script: &str, by_agent: bool, confirmed: bool, say: run::Say) -> Result<Value> {
    let p = store.project(project)?;
    let known = detect::scripts(&p.root, p.apps.get(app).with_context(|| format!("no app \"{app}\""))?);
    let script = known.into_iter().find(|s| s.name == script).with_context(|| format!("{app} has no script \"{script}\""))?;
    if script.serves {
        let options = Options { only: vec![app.into()], commands: [(app.to_string(), script.run)].into(), confirmed, restart: false };
        return Ok(serde_json::to_value(run::start(store, project, env, &options, say)?)?);
    }
    Ok(json!(run::task(store, project, env, &run::Task { app, command: &script.run, foreign: by_agent, by_agent, confirmed }, say)?))
}

/// Changes how an app is always started. Everything that is left out stays.
fn set_app(store: &mut Store, project: &str, name: &str, a: &Value) -> Result<()> {
    let p = store.project(project)?;
    let mut app = p.apps.get(name).with_context(|| format!("{project} has no app \"{name}\". Known: {}", list(p.apps.keys())))?.clone();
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
    if app.memory.as_ref().is_some_and(|m| !m.trim_end_matches(['m', 'g']).chars().all(|c| c.is_ascii_digit()) || m.len() < 2) {
        bail!("memory: a number with m or g, such as 4g");
    }
    check_recipe(&store.docker(project)?, &p.root, &app)?;
    store.change(|s, _| {
        s.projects.get_mut(project).context("project")?.apps.insert(name.into(), app);
        Ok(())
    })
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
    fn a_strangers_recipe_can_not_leave_its_folder() {
        let root = std::env::temp_dir();
        let app = |dir: &str, packages: &str, image: &str| App { dir: dir.into(), packages: Some(packages.into()), image: image.into(), ..Default::default() };
        assert!(check_recipe(&Docker::Here, &root, &app(".", "node_modules", "node:24")).is_ok());
        assert!(check_recipe(&Docker::Here, &root, &app("..", "node_modules", "node:24")).is_err());
        assert!(check_recipe(&Docker::Here, &root, &app(".", "../x", "node:24")).is_err());
        assert!(check_recipe(&Docker::Here, &root, &app(".", "/x", "node:24")).is_err());
        assert!(check_recipe(&Docker::Here, &root, &app(".", "node_modules", "--privileged")).is_err());
    }
}
