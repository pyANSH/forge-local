//! Everything the window, the phone and other paired computers can do, as one set of named requests. Values of
//! variables go in and never come out.

use crate::docker::{Call, Container, Docker, distributions};
use crate::model::{ALL_APPS, Button, Place, Store, Way, check_name, check_variable};
use crate::run::{self, Options};
use crate::{approve, ask, aws, bypass, clean, code, detect, dotenv, helper, import as bring, link, mcp, net, power, services, share};
use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader};
use std::sync::Mutex;

/// Requests that take longer than a moment run on their own; the asker looks at their progress with `job`.
const LONG: [&str; 16] = ["look_in", "import", "clean_look", "clean", "init", "press", "add", "start", "stop", "seed", "save", "restore", "share", "unshare", "login", "orbit_connect"];

#[derive(Default)]
struct Job {
    lines: Vec<String>,
    end: Option<Result<Value, String>>,
}
static JOBS: Mutex<BTreeMap<u64, Job>> = Mutex::new(BTreeMap::new());

fn jobs() -> std::sync::MutexGuard<'static, BTreeMap<u64, Job>> {
    JOBS.lock().unwrap_or_else(|e| e.into_inner())
}

fn begin(op: &str, args: &Value) -> u64 {
    let mut all = jobs();
    let id = all.keys().last().map_or(1, |n| n + 1);
    // Only the newest ended ones are kept.
    while all.values().filter(|j| j.end.is_some()).count() > 20 {
        let oldest = all.iter().find(|(_, j)| j.end.is_some()).map(|(id, _)| *id);
        oldest.map(|id| all.remove(&id));
    }
    all.insert(id, Job::default());
    let (op, args) = (op.to_string(), args.clone());
    std::thread::spawn(move || {
        let say = |line: &str| {
            if let Some(job) = jobs().get_mut(&id) {
                job.lines.push(line.into());
                // A command can print a lot, and every look at the progress brings all of it.
                if job.lines.len() > 400 {
                    job.lines.drain(..200);
                }
            }
        };
        let end = std::panic::catch_unwind(|| long(&op, &args, &say)).unwrap_or_else(|_| bail!("Forge hit an error of its own"));
        if let Some(job) = jobs().get_mut(&id) {
            job.end = Some(end.map_err(|e| format!("{e:#}")));
        }
    });
    id
}

/// Requests from a paired device. Who else may connect stays a matter of the computer itself.
pub fn from_device(op: &str, args: &Value) -> Result<Value> {
    from_paired("a paired device", op, args)
}

/// The same, with the device's name for the activity list. A paired device counts as the person at this computer:
/// it may do everything the window here does, apart from what decides who may connect, and what opens on this screen.
pub fn from_paired(device: &str, op: &str, args: &Value) -> Result<Value> {
    if let Some(why) = here_only(op) {
        bail!("{why}");
    }
    if op == "shell_command" {
        let line = shell_command(&mut Store::open()?, args)?["line"].as_str().unwrap_or_default().to_string();
        bail!("A shell opens in a terminal on {} itself, so it can't open from another device. Run this there: {line}", net::own_name());
    }
    answer(device, false, op, args)
}

/// Why a request of the window here is not for paired devices.
pub fn here_only(op: &str) -> Option<&'static str> {
    Some(match op {
        "offer" | "pair" => "pairing happens at the computer itself, so a lost phone can't let others in",
        "device_access" | "home" | "remove_device" => "who may connect to this computer is chosen at the computer itself",
        "computers" | "sync" | "forget" => "these are the computers this one controls, chosen at the computer itself",
        _ => return None,
    })
}

/// What both the window and paired devices may ask. `by`: who asks, for the activity list. `here`: it is the window of
/// this computer. Both count as the person: `forge ask` has asked them before it comes here, see ask.rs.
fn answer(by: &str, here: bool, op: &str, args: &Value) -> Result<Value> {
    if LONG.contains(&op) {
        return Ok(json!({"job": begin(op, args)}));
    }
    // The questions of commands that wait for a person here, see approve.rs.
    match op {
        "approvals" => return Ok(approve::waiting(here)),
        "approve" => return approve::decide(by, here, args),
        // Along with what is asked for every few seconds anyway.
        "overview" => {
            let mut all = overview(&Store::open()?)?;
            all["approvals"] = approve::waiting(here);
            return Ok(all);
        }
        _ => {}
    }
    if op == "bypass_set" {
        // Agents never get here: MCP has no such tool.
        let store = &mut Store::open()?;
        let minutes = match &args["minutes"] {
            Value::Null if args["on"].as_bool() == Some(true) => Some(bypass::USUAL_MINUTES),
            Value::Null => None,
            m => Some(m.as_u64().context("minutes: a whole number from 1 to 1440, or null to turn it off")?),
        };
        bypass::set(store, minutes, by)?;
        return Ok(bypass::status(store));
    }
    quick(op, args)
}

/// The line that opens a shell in an app's container, for a terminal on this computer.
fn shell_command(store: &mut Store, args: &Value) -> Result<Value> {
    let get = |key: &str| args[key].as_str().with_context(|| format!("\"{key}\" is missing"));
    let (project, app) = (get("project")?, get("app")?);
    if !store.project(project)?.apps.contains_key(app) {
        bail!("{project} has no app \"{app}\"");
    }
    let mut words: Vec<String> = vec!["shell".into(), project.into(), app.into()];
    if let Some(env) = args["env"].as_str() {
        store.env(project, env)?;
        words.push(env.into());
    }
    for flag in ["secrets", "heavy", "limited"].into_iter().filter(|f| args[*f].as_bool() == Some(true)) {
        words.push(format!("--{flag}"));
    }
    let program = crate::keep::program()?.display().to_string();
    let quote = |w: &str| if w.contains([' ', '\'', '"']) { if cfg!(windows) { format!("\"{w}\"") } else { crate::docker::quoted(w) } } else { w.to_string() };
    let line = std::iter::once(program.as_str()).chain(words.iter().map(String::as_str)).map(quote).collect::<Vec<_>>().join(" ");
    Ok(json!({"program": program, "args": words, "line": line}))
}

/// Requests from the window on this device. `computer`: the paired one they are meant for.
pub fn from_window(computer: Option<&str>, op: &str, args: &Value) -> Result<Value> {
    let store = &mut Store::open()?;
    let get = |key: &str| args[key].as_str().with_context(|| format!("\"{key}\" is missing"));
    if let Some(computer) = computer {
        if op == "open" {
            // Everything the pages may call comes along.
            let (project, app) = (get("project")?, get("app")?);
            let notes = link::bring_here(store, computer, project)?;
            let port = link::here(computer, project).into_iter().find(|(a, _)| a.as_deref() == Some(app)).with_context(|| [vec![format!("{app} isn't running")], notes.clone()].concat().join(". "))?.1;
            return Ok(json!({"address": format!("http://localhost:{port}"), "notes": notes}));
        }
        if op == "close_here" {
            link::close_here(store, computer, get("project")?)?;
            return Ok(json!(true));
        }
        let mut answer = link::ask(store, computer, op, args)?;
        if op == "status" {
            let here = link::here(computer, get("project")?);
            for app in answer["apps"].as_array_mut().into_iter().flatten() {
                app["here"] = json!(here.iter().find(|(a, _)| a.as_deref() == app["app"].as_str()).map(|(_, port)| format!("localhost:{port}")));
            }
            if let Some(notes) = answer["notes"].as_array_mut() {
                notes.extend(link::notes_here(computer, get("project")?).into_iter().map(Value::from));
            }
        }
        if op == "overview" {
            let addresses = answer["addresses"].as_array().into_iter().flatten().filter_map(|a| a.as_str().map(String::from)).collect();
            link::remember(store, computer, answer["name"].as_str().unwrap_or("computer"), addresses)?;
        }
        return Ok(answer);
    }
    Ok(match op {
        // A terminal opens on this screen, so only the window here offers it.
        "agents" => helper::offer(store, get("project")?, true)?,
        "agent" => helper::start(store, get("project")?, get("with")?, &wish(args), true)?,
        // The window opens a terminal with it; the shell itself asks there what it needs to.
        "shell_command" => shell_command(store, args)?,
        "computers" => json!({
            "own": net::own_name(),
            "computers": store.state.computers.iter().map(|(key, c)| json!({"key": key, "name": c.name, "sync": c.sync})).collect::<Vec<_>>(),
        }),
        "pair" => json!(link::pair(store, get("code")?, args["name"].as_str().unwrap_or(&net::own_name()))?),
        "sync" => {
            link::sync(store, get("key")?, args["on"].as_bool().context("on")?)?;
            json!(true)
        }
        "forget" => {
            link::forget(store, get("key")?)?;
            json!(true)
        }
        "device_access" => {
            let on = args["on"].as_bool().context("on")?;
            if on {
                net::open_firewall(link::port())?;
                link::listen()?;
            }
            store.change(|s, _| { s.settings.devices = on; Ok(()) })?;
            if !on {
                link::nudge();
            }
            json!(true)
        }
        "home" => {
            let router = net::router().context("this computer is on no home network now")?;
            let on = args["on"].as_bool().context("on")?;
            store.change(|s, _| {
                s.settings.home.retain(|h| *h != router.id);
                if on {
                    s.settings.home.push(router.id);
                }
                Ok(())
            })?;
            json!(true)
        }
        "offer" => {
            let text = link::offer(store)?;
            let code = qrcodegen::QrCode::encode_text(&text, qrcodegen::QrCodeEcc::Low).map_err(|_| anyhow::anyhow!("the code is too long"))?;
            let rows: Vec<String> = (0..code.size()).map(|y| (0..code.size()).map(|x| if code.get_module(x, y) { '1' } else { '0' }).collect()).collect();
            json!({"text": text, "rows": rows})
        }
        _ => answer("the Forge window", true, op, args)?,
    })
}

/// What an agent is asked to do.
fn wish(a: &Value) -> helper::Wish<'_> {
    let get = |key: &str| a[key].as_str().map(str::trim).filter(|t| !t.is_empty());
    helper::Wish { env: get("env"), error: get("error"), note: get("note") }
}

/// The ports of a running project that a browser uses. Databases stay on the computer.
pub fn ports(store: &Store, project: &str) -> Result<Vec<Way>> {
    let pod = store.docker(project)?.containers(Some(project))?.into_iter().find(|c| c.role == "pod" && c.running).with_context(|| format!("{project} isn't running"))?;
    ports_of(store, &pod)
}

pub fn ports_of(store: &Store, pod: &Container) -> Result<Vec<Way>> {
    let p = store.project(&pod.project)?;
    let env = store.env(&pod.project, &pod.env)?;
    let mut apps = BTreeMap::new();
    for (name, app) in p.apps.keys().filter_map(|n| Some((n, p.app_now(n)?))) {
        apps.insert(run::port_of(&app, &env.values(&store.vault, name)?), name.clone());
    }
    Ok(run::pairs(&pod.ports)
        .into_iter()
        .filter(|(inside, _)| !services::ALL.iter().any(|s| s.port == *inside))
        .map(|(inside, outside)| Way { app: apps.get(&inside).cloned(), inside, outside })
        .collect())
}

fn quick(op: &str, a: &Value) -> Result<Value> {
    let store = &mut Store::open()?;
    let get = |key: &str| a[key].as_str().with_context(|| format!("\"{key}\" is missing"));
    // `forge ask` says so itself, see ask.rs.
    let by_command = a["agent"].as_bool() == Some(true);
    Ok(match op {
        "job" => {
            let id = a["id"].as_u64().context("id")?;
            let all = jobs();
            let job = all.get(&id).context("that isn't running any more")?;
            match &job.end {
                None => json!({"lines": job.lines}),
                Some(Ok(result)) => json!({"lines": job.lines, "result": result}),
                Some(Err(error)) => json!({"lines": job.lines, "error": error}),
            }
        }
        "project" => project(store, get("project")?)?,
        "status" => {
            let mut status = serde_json::to_value(run::status(store, get("project")?)?)?;
            status["bypass"] = bypass::status(store);
            status
        }
        "bypass" => bypass::status(store),
        "activity" => {
            let all = bypass::activity(&store.state);
            let of = |x: &&Value| a["project"].as_str().is_none_or(|p| x["project"] == p || x["project"] == "");
            let most = a["limit"].as_u64().map_or(usize::MAX, |n| n as usize);
            all.as_array().into_iter().flatten().filter(of).take(most).cloned().collect()
        }
        "ports" => json!(ports(store, get("project")?)?),
        "usage" => json!(run::usage(store, get("project")?)?),
        "limits" => json!({
            "power_saver": power::power_saver(), "gaming": power::orbit_gaming(store), "orbit_connected": store.state.orbit.is_some(),
            "limits": store.state.settings.limits,
            "project": a["project"].as_str().and_then(|p| store.state.projects.get(p)).map(|p| json!(p.limits)),
            "bypass": bypass::status(store),
        }),
        "limits_set" => {
            let limits: crate::model::Limits = serde_json::from_value(a["limits"].clone()).context("limits")?;
            crate::model::Caps { cpus: limits.cpus, memory: limits.memory.clone() }.check()?;
            store.change(|s, _| { s.settings.limits = limits; Ok(()) })?;
            json!(true)
        }
        "project_limits_set" => {
            let project = get("project")?;
            let caps: Option<crate::model::Caps> = serde_json::from_value(a["limits"].clone()).context("limits")?;
            if let Some(caps) = &caps {
                caps.check()?;
            }
            store.change(|s, _| { s.projects.get_mut(project).with_context(|| format!("no project \"{project}\""))?.limits = caps; Ok(()) })?;
            json!(true)
        }
        "orbit_forget" => {
            power::orbit_forget(store)?;
            json!(true)
        }
        "running" => link::running(store, a["since"].as_str())?,
        "logs" => json!(run::logs(store, get("project")?, get("part")?, a["lines"].as_u64().unwrap_or(200).min(2000) as usize, a["errors"].as_bool().unwrap_or(false))?),
        "folders" => folders(store, a["path"].as_str().unwrap_or_default())?,
        "agents" => helper::offer(store, get("project")?, false)?,
        "agent" => helper::start(store, get("project")?, get("with")?, &wish(a), false)?,
        // Reading the code, see code.rs.
        "code_places" => code::places(store, get("project")?)?,
        "code_changes" => code::changes(store, get("project")?, get("place")?, get("of")?)?,
        "code_diff" => code::diff(store, get("project")?, get("place")?, get("of")?, get("path")?)?,
        "code_tree" => code::tree(store, get("project")?, get("place")?)?,
        "code_file" => code::file(store, get("project")?, get("place")?, get("path")?, a["at"].as_str())?,
        "code_find" => code::find(store, get("project")?, get("place")?, get("text")?, a["word"].as_bool() == Some(true))?,
        "code_send" => code::send(store, get("project")?, get("place")?, a)?,
        "button_set" => {
            let mut button: Button = serde_json::from_value(a["button"].clone()).context("button")?;
            button.agent = a["agent"].as_bool().unwrap_or(false);
            mcp::set_button(store, get("project")?, get("name")?, button, a["instead_of"].as_str())?;
            json!(true)
        }
        "step_set" => {
            let mut step: crate::model::Step = serde_json::from_value(a["step"].clone()).context("step")?;
            step.agent = a["agent"].as_bool().unwrap_or(false);
            mcp::set_step(store, get("project")?, step, a["instead_of"].as_str())?;
            json!(true)
        }
        "step_remove" => {
            mcp::remove_step(store, get("project")?, get("name")?, a["agent"].as_bool().unwrap_or(false))?;
            json!(true)
        }
        "button_remove" => {
            mcp::remove_button(store, get("project")?, get("name")?, a["agent"].as_bool().unwrap_or(false))?;
            json!(true)
        }
        "press_stop" => {
            run::stop_tasks(store, get("project")?)?;
            json!(true)
        }
        "env_add" => {
            mcp::add_env(store, get("project")?, get("env")?)?;
            json!(true)
        }
        // Names only: which values are new, the same, or different from those saved.
        "env_import_look" => json!(dotenv::import_look(store, get("project")?, get("env")?, a["app"].as_str().unwrap_or(ALL_APPS), get("text")?, by_command)?),
        "env_import" => {
            let (project, env, app) = (get("project")?, get("env")?, a["app"].as_str().unwrap_or(ALL_APPS));
            store.env(project, env)?;
            json!(dotenv::import(store, project, env, app, get("text")?, &dotenv::Replace::from_json(&a["replace"])?, by_command)?)
        }
        // The values, for a person: the window here or a paired device. Agents have no way to this.
        "env_export" => {
            let (project, env) = (get("project")?, get("env")?);
            if store.env(project, env)?.protected {
                typed(a, env)?;
            }
            let (text, count) = dotenv::export(store, project, env, a["app"].as_str().unwrap_or(ALL_APPS))?;
            json!({"text": text, "count": count})
        }
        "env_vault_look" => json!(dotenv::vault_look(store, get("project")?, a["env"].as_str(), by_command)?),
        "env_vault" => json!(dotenv::vault(store, get("project")?, a["env"].as_str(), &dotenv::Replace::from_json(&a["replace"])?, by_command)?),
        "env_revert_look" => json!(dotenv::revert_look(store, get("project")?, a["current"].as_bool().unwrap_or(false), by_command)?),
        // Values come out here as well, so a protected environment needs its name as in env_export.
        "env_revert" => {
            let files: Vec<String> = a["file"].as_str().map(String::from).into_iter().collect();
            let (p, chosen) = (store.project(get("project")?)?, dotenv::stored(store, get("project")?, &files)?);
            if let Some(word) = ask::word(store, get("project")?, chosen.iter().filter_map(|(_, f)| dotenv::env_of(p, f)).map(|(name, _)| name))? {
                typed(a, &word)?;
            }
            json!(dotenv::revert(store, get("project")?, &files, a["force"].as_bool().unwrap_or(false), a["current"].as_bool().unwrap_or(false))?)
        }
        "env_set" => {
            let (project, env, name, value) = (get("project")?, get("env")?, get("name")?, get("value")?);
            check_variable(name)?;
            store.change(|s, vault| s.env_mut(project, env)?.set(vault, a["app"].as_str().unwrap_or(ALL_APPS), name, value))?;
            json!(true)
        }
        "env_unset" => {
            let (project, env, name) = (get("project")?, get("env")?, get("name")?);
            store.change(|s, _| Ok(s.env_mut(project, env)?.vars.get_mut(a["app"].as_str().unwrap_or(ALL_APPS)).and_then(|v| v.remove(name))))?;
            json!(true)
        }
        "env_rename" => {
            rename_env(store, get("project")?, get("env")?, get("to")?)?;
            json!(true)
        }
        "env_protect" => {
            let (project, env, on) = (get("project")?, get("env")?, a["on"].as_bool().context("on")?);
            if !on {
                typed(a, env)?;
            }
            protect(store, project, env, on)?;
            json!(true)
        }
        "env_service" => {
            let (project, env, service) = (get("project")?, get("env")?, get("service")?);
            services::get(service).context("unknown service")?;
            let place = match get("place")? { "local" => Some(Place::Local), "remote" => Some(Place::Remote), _ => None };
            store.change(|s, _| {
                let services = &mut s.env_mut(project, env)?.services;
                match place {
                    Some(place) => services.insert(service.into(), place),
                    None => services.remove(service),
                };
                Ok(())
            })?;
            json!(true)
        }
        "env_aws" => {
            let (project, env, profile, region) = (get("project")?, get("env")?, get("profile")?.trim(), get("region")?.trim());
            let of = |text: &str| Some(text.to_string()).filter(|t| !t.is_empty());
            if !profile.chars().chain(region.chars()).all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)) || profile.starts_with('-') {
                bail!("\"{profile}\" is not an AWS profile name");
            }
            store.change(|s, _| { let e = s.env_mut(project, env)?; (e.aws_profile, e.aws_region) = (of(profile), of(region)); Ok(()) })?;
            json!(true)
        }
        "env_remove" => {
            let (project, env) = (get("project")?, get("env")?);
            typed(a, env)?;
            remove_env(store, project, env)?;
            json!(true)
        }
        "remove" => {
            let project = get("project")?;
            typed(a, project)?;
            run::stop(store, project)?;
            store.change(|s, _| Ok(s.remove_project(project)))?;
            json!(true)
        }
        "devices" => {
            let s = &store.state;
            json!({
                "on": s.settings.devices, "port": link::port(), "addresses": net::addresses(),
                "home": net::router().map(|r| s.settings.home.contains(&r.id)), "router": net::router().map(|r| r.address),
                "devices": s.devices.iter().map(|(key, d)| json!({"key": key, "name": d.name, "added": d.added, "seen": d.seen})).collect::<Vec<_>>(),
            })
        }
        "connect_wsl" => {
            crate::moving::connect_terminal(get("distribution")?)?;
            json!(true)
        }
        "older" => json!(distributions().into_iter().filter(|d| crate::moving::exists_in(d)).collect::<Vec<_>>()),
        "move_from_wsl" => {
            let distribution = get("distribution")?;
            let moved = crate::moving::from_distribution(store, distribution)?;
            crate::moving::connect_terminal(distribution)?;
            json!(moved)
        }
        "remove_device" => {
            let key = get("key")?;
            store.change(|s, _| Ok(s.devices.remove(key)))?;
            json!(true)
        }
        "settings" => json!({"windows": cfg!(windows), "run_in": store.state.settings.run_in, "distributions": distributions(), "key_place": store.vault.key_place}),
        "run_in" => {
            let place = get("place")?;
            if !(place.is_empty() || place == "windows" || place.strip_prefix("wsl:").is_some_and(|d| distributions().iter().any(|x| x == d))) {
                bail!("there is no {place} on this computer");
            }
            store.change(|s, _| { s.settings.run_in = place.into(); Ok(()) })?;
            json!(true)
        }
        other => bail!("this version of Forge doesn't know \"{other}\""),
    })
}

/// A person said yes to a risky command or set-up step, this time.
fn sure(a: &Value) -> bool {
    a["confirm_risky"].as_bool() == Some(true)
}

/// What is asked for twice in the window: the name, typed by a person.
fn typed(a: &Value, name: &str) -> Result<()> {
    if a["confirm"].as_str() != Some(name) {
        bail!("type {name} to confirm");
    }
    Ok(())
}

fn long(op: &str, a: &Value, say: &(dyn Fn(&str) + Sync)) -> Result<Value> {
    let store = &mut Store::open()?;
    let get = |key: &str| a[key].as_str().with_context(|| format!("\"{key}\" is missing"));
    let names = |key: &str| a[key].as_array().into_iter().flatten().filter_map(|v| v.as_str().map(String::from)).collect::<Vec<_>>();
    share::close_expired(store).ok();
    // Protected environments need the typed name here as well.
    let confirmed = |store: &Store, project: &str, env: &str| -> Result<bool> {
        let protected = store.env(project, env)?.protected;
        if protected {
            typed(a, env)?;
        }
        Ok(protected)
    };
    Ok(match op {
        "add" => {
            say("looking at the folder");
            let (name, apps) = mcp::add_project(store, &mcp::given_path(get("path")?), a["name"].as_str(), &names("apps"), false)?;
            json!({"project": name, "apps": apps})
        }
        // Nothing is changed yet: the user chooses from what there is.
        "look_in" => {
            let path = match a["address"].as_str() {
                Some(address) => bring::clone(store, address, a["into"].as_str().map(mcp::given_path).as_deref(), &|l| say(l))?,
                None => mcp::given_path(get("path")?),
            };
            say("looking for projects");
            json!({"path": path, "found": bring::look_in(store, &path)?})
        }
        "import" => {
            let wish = bring::Wish { name: a["name"].as_str(), apps: &names("apps"), env_files: a["env_files"].as_bool().unwrap_or(false) };
            let (name, said) = bring::import(store, &mcp::given_path(get("path")?), &wish, &|l| say(l))?;
            json!({"project": name, "said": said})
        }
        "clean_look" => json!(clean::look(store, a["of"].as_str(), &|l| say(l))?),
        "clean" => {
            let sure = a["confirm"].as_str() == Some("delete");
            let (freed, kept) = clean::clean(store, a["of"].as_str(), &names("ids"), sure, &|l| say(l))?;
            json!({"freed": clean::size(freed), "kept": kept})
        }
        "init" => {
            let (project, env) = (get("project")?, get("env")?);
            let confirmed = confirmed(store, project, env)?;
            serde_json::to_value(mcp::run_init(store, project, env, confirmed, sure(a), &|l| say(l))?)?
        }
        "start" => {
            let (project, env) = (get("project")?, get("env")?);
            let options = Options { only: names("only"), confirmed: confirmed(store, project, env)?, restart: a["restart"].as_bool().unwrap_or(false), limited: a["limited"].as_bool().unwrap_or(false), sure: sure(a), ..Default::default() };
            serde_json::to_value(run::start(store, project, env, &options, &|l| say(l))?)?
        }
        "press" => {
            let (project, env, by_agent) = (get("project")?, get("env")?, a["agent"].as_bool().unwrap_or(false));
            let asked = mcp::Asked { by_agent, confirmed: confirmed(store, project, env)?, sure: sure(a) && !by_agent, limited: a["limited"].as_bool().unwrap_or(false) };
            match a["script"].as_str() {
                Some(script) => mcp::press_script(store, project, env, get("app")?, script, asked, &|l| say(l))?,
                None => mcp::press(store, project, env, get("name")?, asked, &|l| say(l))?,
            }
        }
        "stop" => {
            run::stop(store, get("project")?)?;
            json!(true)
        }
        "seed" => {
            let project = get("project")?;
            let env = run::current(store, project)?;
            let confirmed = confirmed(store, project, &env)?;
            let by_agent = a["agent"].as_bool().unwrap_or(false);
            if let (Some(app), Some(command)) = (a["app"].as_str(), a["command"].as_str()) {
                mcp::save_seed(store, project, &env, app, command, by_agent)?;
            }
            say("filling the local database");
            json!(run::seed(store, project, confirmed, by_agent)?)
        }
        "save" => json!(run::save(store, get("project")?, get("env")?, get("name")?)?),
        "restore" => {
            typed(a, get("env")?)?;
            json!(run::restore(store, get("project")?, get("env")?, get("name")?)?)
        }
        "share" => {
            let (project, app, with) = (get("project")?, get("app")?, names("with"));
            let links = if a["public"].as_bool().unwrap_or(false) {
                share::public(store, project, app, &with, a["minutes"].as_u64().unwrap_or(60), &|l| say(l))?
            } else {
                share::tailnet(store, project, app, &with, &|l| say(l))?
            };
            links.iter().map(|(app, link)| json!({"app": app, "link": link})).collect()
        }
        "unshare" => {
            share::close(store, get("project")?)?;
            json!(true)
        }
        "login" => {
            login(store, get("project")?, get("env")?, say)?;
            json!(true)
        }
        "orbit_connect" => {
            power::orbit_connect(store, say)?;
            json!(true)
        }
        other => bail!("unknown request {other}"),
    })
}

/// Signs in to AWS on the computer; the page to approve it on can be opened anywhere, a phone included.
pub fn login(store: &Store, project: &str, env: &str, say: &dyn Fn(&str)) -> Result<()> {
    let d = store.docker(project)?;
    let profile = store.env(project, env)?.aws_profile.clone().context("this environment uses no AWS account")?;
    if aws::check(&d, &profile).is_err() {
        // Older versions of the AWS command line show a code by themselves and don't know the option.
        for extra in [&["--use-device-code"][..], &[]] {
            let mut run = d.start("aws", &[&["sso", "login", "--no-browser", "--profile", &profile][..], extra].concat(), &Call::default())?;
            let errors = run.0.stderr.take().context("aws")?;
            for line in BufReader::new(run.0.stdout.take().context("aws")?).lines() {
                let line = line?;
                if !line.trim().is_empty() {
                    say(line.trim());
                }
            }
            if run.0.wait()?.success() {
                break;
            }
            let error = std::io::read_to_string(errors)?;
            if extra.is_empty() || !error.contains("nknown options") {
                bail!("the sign-in didn't finish: {}", error.trim());
            }
        }
        aws::check(&d, &profile)?;
    }
    if run::current(store, project).is_ok_and(|c| c == env) {
        aws::renew(store, project, env)?;
    }
    Ok(())
}

fn overview(store: &Store) -> Result<Value> {
    let mut running: BTreeMap<String, (String, Vec<String>, usize)> = BTreeMap::new();
    let mut problems = Vec::new();
    let known = store.dockers();
    let answers: Vec<_> = std::thread::scope(|s| known.iter().map(|d| s.spawn(|| d.containers(None))).collect::<Vec<_>>().into_iter().map(|t| t.join()).collect());
    for answer in answers {
        match answer {
            Ok(Ok(all)) => {
                for pod in all.iter().filter(|c| c.role == "pod" && c.running) {
                    let up = all.iter().filter(|c| c.project == pod.project && c.role == "app" && c.running).map(|c| c.part.clone()).collect();
                    // A group can run without the other apps.
                    let started = all.iter().filter(|c| c.project == pod.project && c.role == "app").count();
                    running.insert(pod.project.clone(), (pod.env.clone(), up, started));
                }
            }
            Ok(Err(error)) => problems.push(format!("{error:#}")),
            Err(_) => problems.push("Docker couldn't be asked".into()),
        }
    }
    Ok(json!({
        "name": net::own_name(), "addresses": net::addresses(), "version": env!("CARGO_PKG_VERSION"), "problems": problems,
        "projects": store.state.projects.iter().map(|(name, p)| {
            let now = running.get(name);
            json!({
                "project": name, "folder": p.root, "place": Docker::named(&p.place).name(), "last_env": p.last_env, 
                "apps": p.apps.keys().map(|a| json!({"app": a, "up": now.is_some_and(|(_, up, _)| up.contains(a))})).collect::<Vec<_>>(),
                "envs": p.envs.iter().map(|(n, e)| json!({"env": n, "protected": e.protected})).collect::<Vec<_>>(),
                "running": now.map(|(env, up, started)| json!({"env": env, "up": up.len(), "all": started})),
            })
        }).collect::<Vec<_>>(),
    }))
}

fn project(store: &Store, name: &str) -> Result<Value> {
    let p = store.project(name)?;
    let points = run::restore_points(store, name).unwrap_or_default();
    let mut envs = Vec::new();
    for (env_name, e) in &p.envs {
        let mut places = BTreeMap::new();
        for (app_name, app) in &p.apps {
            let values = e.values(&store.vault, app_name)?;
            for key in &app.needs {
                let remote = run::place(e, key, &values, &app.needs) == Place::Remote;
                let known: &mut bool = places.entry(key.clone()).or_insert(false);
                *known |= remote;
            }
        }
        envs.push(json!({
            "env": env_name, "protected": e.protected, "aws": e.aws_profile, "region": e.aws_region, "tunnels": e.tunnels.keys().collect::<Vec<_>>(),
            "services": places.iter().map(|(k, remote)| json!({"service": k, "place": if *remote { "remote" } else { "local" }, "chosen": e.services.contains_key(k)})).collect::<Vec<_>>(),
            "variables": e.vars.iter().filter(|(app, _)| *app == ALL_APPS || p.apps.contains_key(*app)).flat_map(|(app, names)| names.keys().map(move |n| json!({"app": app, "name": n}))).collect::<Vec<_>>(),
            "seed": e.seed.as_ref().map(|s| json!({"app": s.app, "command": s.command, "agent": s.agent})),
            "points": points.get(&e.id).cloned().unwrap_or_default(),
        }));
    }
    Ok(json!({
        "project": name, "folder": p.root, "envs": envs, "limits": p.limits,
        "vaulted": p.vaulted.iter().map(|(path, f)| json!({"path": path, "env": dotenv::env_of(p, f).map(|(n, _)| n)})).collect::<Vec<_>>(),
        "apps": p.apps.iter().map(|(n, a)| json!({"app": n, "run": a.run, "now": p.now.commands.get(n), "port": a.port, "needs": a.needs, "scripts": detect::scripts(&p.root, a)})).collect::<Vec<_>>(),
        "buttons": p.buttons.iter().map(|(n, b)| {
            let mut button = json!(b);
            button["name"] = json!(n);
            for (key, value) in [("agent", b.agent), ("heavy", b.heavy), ("risky", run::risky_button(p, b))] {
                button[key] = json!(value);
            }
            button
        }).collect::<Vec<_>>(),
        "init": p.init.iter().map(|s| {
            let mut step = json!(s);
            for (key, value) in [("makes", json!(s.makes)), ("from", json!(s.from)), ("agent", json!(s.agent)), ("heavy", json!(s.heavy)), ("risky", json!(run::risky_step(p, s))), ("due", json!(run::is_due(p, s)))] {
                step[key] = value;
            }
            step
        }).collect::<Vec<_>>(),
    }))
}

/// Lets a phone choose a project folder. Names only.
fn folders(store: &Store, path: &str) -> Result<Value> {
    let start = || -> Vec<String> {
        let mut out: Vec<String> = dirs::home_dir().map(|h| h.display().to_string()).into_iter().collect();
        for name in distributions() {
            let home = Docker::Wsl(name.clone()).output("sh", &["-c", "echo $HOME"], &Call::default());
            out.extend(home.ok().map(|o| crate::docker::from_wsl(&name, String::from_utf8_lossy(&o.stdout).trim()).display().to_string()));
        }
        out.extend(store.state.projects.values().filter_map(|p| p.root.parent().map(|r| r.display().to_string())));
        out.sort();
        out.dedup();
        out
    };
    if path.is_empty() {
        return Ok(json!({"path": "", "folders": start()}));
    }
    let path = mcp::given_path(path);
    let mut folders: Vec<String> = std::fs::read_dir(&path)
        .with_context(|| format!("{} can't be opened", path.display()))?
        .flatten()
        .filter(|e| e.path().is_dir())
        .map(|e| e.path().display().to_string())
        .filter(|p| !p.rsplit(['/', '\\']).next().unwrap_or_default().starts_with('.'))
        .collect();
    folders.sort_by_key(|f| f.to_lowercase());
    Ok(json!({"path": path, "parent": path.parent(), "folders": folders}))
}

// ---- shared with the command line ----

/// Every value of the text, also those that replace another one.
pub fn import(s: &mut Store, project: &str, env: &str, app: &str, text: &str) -> Result<String> {
    dotenv::import(s, project, env, app, text, &dotenv::Replace::All, false)
}

pub fn rename_env(s: &mut Store, project: &str, env: &str, to: &str) -> Result<()> {
    check_name("environment", to)?;
    if run::current(s, project).is_ok_and(|c| c == env) {
        bail!("stop {project} first");
    }
    s.change(|state, _| {
        let p = state.projects.get_mut(project).context("no such project")?;
        if p.envs.contains_key(to) {
            bail!("{to} already exists");
        }
        let e = p.envs.remove(env).with_context(|| format!("no environment \"{env}\""))?;
        p.envs.insert(to.into(), e);
        if p.last_env.as_deref() == Some(env) {
            p.last_env = Some(to.into());
        }
        Ok(())
    })
}

pub fn protect(s: &mut Store, project: &str, env: &str, on: bool) -> Result<()> {
    s.change(|state, _| { state.env_mut(project, env)?.protected = on; Ok(()) })?;
    if on && run::current(s, project).is_ok_and(|c| c == env) {
        share::close(s, project)?;
    }
    Ok(())
}

pub fn remove_env(s: &mut Store, project: &str, env: &str) -> Result<()> {
    s.env(project, env)?;
    if run::current(s, project).is_ok_and(|c| c == env) {
        run::stop(s, project)?;
    }
    run::delete_data(s, project, env)?;
    s.change(|state, _| Ok(state.remove_env(project, env)))?;
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::envfile;

    /// A Forge of its own in a new folder, with a project "shop" whose app is "api".
    pub(crate) fn fresh() -> std::path::PathBuf {
        static HOME: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();
        HOME.get_or_init(|| {
            let dir = std::env::temp_dir().join(format!("forge-api-test-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            // The file wins over the system keychain, so the test leaves nothing there.
            std::fs::write(dir.join("vault.key"), "07".repeat(32)).unwrap();
            let state = json!({"projects": {"shop": {"root": dir.join("shop"), "apps": {"api": {"dir": ".", "run": "npm start", "image": "node:24"}}}}});
            std::fs::write(dir.join("state.json"), state.to_string()).unwrap();
            // SAFETY: set once, before any test here reads them; the other tests of this crate open no store without this.
            // Port 0 is any that is free.
            unsafe {
                std::env::set_var("FORGE_HOME", &dir);
                std::env::set_var("FORGE_PORT", "0");
            }
            dir
        })
        .clone()
    }

    #[test]
    fn a_paired_device_may_do_what_the_person_here_does() {
        fresh();
        let ask = |op: &str, args: Value| from_paired("the paired device phone", op, &args);

        // Protected environments: the typed name, as in the window.
        ask("env_add", json!({"project": "shop", "env": "prod"})).unwrap();
        ask("env_protect", json!({"project": "shop", "env": "prod", "on": true})).unwrap();
        assert!(format!("{:#}", ask("env_protect", json!({"project": "shop", "env": "prod", "on": false})).unwrap_err()).contains("type prod"));
        ask("env_protect", json!({"project": "shop", "env": "prod", "on": false, "confirm": "prod"})).unwrap();

        // Limits, everywhere and for one project.
        ask("limits_set", json!({"limits": {"cpus": 3.0, "memory": "3g", "power_saver": true, "gaming": false}})).unwrap();
        ask("project_limits_set", json!({"project": "shop", "limits": {"cpus": 1.5, "memory": "1g"}})).unwrap();
        let limits = ask("limits", json!({"project": "shop"})).unwrap();
        assert_eq!(limits["limits"]["cpus"], 3.0);
        assert_eq!(limits["project"]["memory"], "1g");

        // Bypass mode, with the device named in the activity.
        let on = ask("bypass_set", json!({"minutes": 30})).unwrap();
        assert_eq!(on["on"], true);
        assert!(on["until"].as_u64().unwrap() > bypass::now() + 29 * 60);
        assert_eq!(ask("limits", json!({})).unwrap()["bypass"]["on"], true);
        assert_eq!(ask("bypass", json!({})).unwrap()["on"], true);
        assert!(ask("activity", json!({"project": "shop"})).unwrap()[0]["what"].as_str().unwrap().contains("phone"));
        assert_eq!(ask("activity", json!({"limit": 1})).unwrap().as_array().unwrap().len(), 1);
        assert!(ask("bypass_set", json!({"minutes": 0})).is_err());
        assert!(ask("bypass_set", json!({"minutes": 24 * 60 + 1})).is_err());
        assert!(ask("bypass_set", json!({"minutes": "soon"})).is_err());
        assert_eq!(ask("bypass_set", json!({"minutes": null})).unwrap()["on"], false);
        assert_eq!(ask("bypass_set", json!({"on": true})).unwrap()["on"], true);
        assert_eq!(ask("bypass_set", json!({})).unwrap()["on"], false);

        ask("settings", json!({})).unwrap();
        // Which devices may connect is not for one of them to say.
        assert!(format!("{:#}", ask("remove_device", json!({"key": "nobody"})).unwrap_err()).contains("chosen at the computer itself"));
        from_window(None, "remove_device", &json!({"key": "nobody"})).unwrap();

        // What can't work from afar says why, instead of "doesn't know".
        let shell = format!("{:#}", ask("shell_command", json!({"project": "shop", "app": "api"})).unwrap_err());
        assert!(shell.contains("can't open from another device") && shell.contains("shell shop api"), "{shell}");
        assert!(format!("{:#}", ask("offer", json!({})).unwrap_err()).contains("pairing happens at the computer"));
        // The window here still gets the line.
        assert!(from_window(None, "shell_command", &json!({"project": "shop", "app": "api"})).unwrap()["line"].as_str().unwrap().contains("shell shop api"));
        finished();
    }

    /// These two and the one in approve.rs share the one Forge; the last to end takes it away.
    pub(crate) fn finished() {
        static ENDED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        if ENDED.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1 == 3 {
            std::fs::remove_dir_all(fresh()).ok();
        }
    }

    #[test]
    fn env_files_go_into_the_vault_and_come_back_as_they_were() {
        let home = fresh();
        let ask = |op: &str, args: Value| from_paired("the paired device phone", op, &args);
        let error = |op: &str, args: Value| format!("{:#}", ask(op, args).unwrap_err());
        let root = home.join("shop");
        std::fs::create_dir_all(&root).unwrap();
        let (dev, staging) = ("# the keys\r\nB=2\r\nA=\"1\"  # first\r\n", "\u{feff}S='x y'\n# end, no new line");
        std::fs::write(root.join(".env"), dev).unwrap();
        std::fs::write(root.join(".env.staging"), staging).unwrap();
        std::fs::write(root.join(".env.example"), "A=example").unwrap();

        // Importing: what differs is named, and nothing is written until someone says what to do with it.
        ask("env_add", json!({"project": "shop", "env": "dev"})).unwrap();
        ask("env_import", json!({"project": "shop", "env": "dev", "app": "api", "text": "A=old\nC=3"})).unwrap();
        let look = ask("env_import_look", json!({"project": "shop", "env": "dev", "app": "api", "text": "A=new\nC=3\nD=4"})).unwrap();
        assert_eq!(look, json!({"new": ["D"], "same": ["C"], "conflicts": ["A"]}));
        // What the app gets counts, also when it is saved for every app.
        ask("env_set", json!({"project": "shop", "env": "dev", "name": "Z", "value": "1"})).unwrap();
        assert_eq!(ask("env_import_look", json!({"project": "shop", "env": "dev", "app": "api", "text": "Z=2"})).unwrap()["conflicts"], json!(["Z"]));
        ask("env_unset", json!({"project": "shop", "env": "dev", "name": "Z"})).unwrap();
        assert!(error("env_import", json!({"project": "shop", "env": "dev", "app": "api", "text": "A=new\nD=4"})).contains("A has another value in dev"));
        assert_eq!(ask("env_import", json!({"project": "shop", "env": "dev", "app": "api", "text": "A=new\nC=3\nD=4", "replace": "none"})).unwrap(), "1 values saved, 1 kept as they were, 1 the same already");
        let export = |env: &str, more: Value| {
            let mut args = json!({"project": "shop", "env": env, "app": "api"});
            args.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            ask("env_export", args).map(|a| envfile::parse(a["text"].as_str().unwrap()))
        };
        assert_eq!(export("dev", json!({})).unwrap(), [("A", "old"), ("C", "3"), ("D", "4")].map(|(k, v)| (k.to_string(), v.to_string())).into());

        // Moving the files: the same conflict, then the files are gone and their values are in the vault.
        let look = ask("env_vault_look", json!({"project": "shop"})).unwrap();
        assert_eq!(look["files"].as_array().unwrap().iter().map(|f| f["path"].as_str().unwrap()).collect::<Vec<_>>(), [".env", ".env.staging"]);
        assert_eq!(look["files"][1]["new_env"], true);
        assert_eq!(look["conflicts"], json!([{"id": "dev/api/A", "env": "dev", "app": "api", "name": "A"}]));
        assert!(error("env_vault", json!({"project": "shop"})).contains("A has another value in Forge"));
        let git = |args: &[&str]| std::process::Command::new("git").arg("-C").arg(&root).args(args).output().is_ok_and(|o| o.status.success());
        if git(&["init", "-q"]) && git(&["add", ".env"]) {
            assert!(error("env_vault", json!({"project": "shop", "replace": "all"})).contains(".env is in git"));
            assert!(git(&["rm", "-q", "--cached", ".env"]));
        }
        let said = ask("env_vault", json!({"project": "shop", "replace": ["dev/api/A"]})).unwrap();
        assert!(said.to_string().contains(".env is in the vault: dev"), "{said}");
        assert!(!root.join(".env").exists() && !root.join(".env.staging").exists() && root.join(".env.example").exists());
        assert_eq!(export("dev", json!({})).unwrap()["A"], "1");
        assert_eq!(export("staging", json!({"app": "api"})).unwrap()["S"], "x y");
        assert!(!std::fs::read_to_string(home.join("state.json")).unwrap().contains("the keys"));
        assert_eq!(ask("project", json!({"project": "shop"})).unwrap()["vaulted"][0], json!({"path": ".env", "env": "dev"}));

        // Back: a file that is there now is replaced only when asked, and the bytes are the same as before.
        std::fs::write(root.join(".env"), "MINE=1\n").unwrap();
        let look = ask("env_revert_look", json!({"project": "shop"})).unwrap();
        assert_eq!((look[0]["there"].clone(), look[0]["same"].clone(), look[1]["there"].clone()), (json!(true), json!(false), json!(false)));
        assert!(error("env_revert", json!({"project": "shop"})).contains(".env is there already"));
        assert!(!root.join(".env.staging").exists(), "nothing is written when one is refused");
        ask("env_revert", json!({"project": "shop", "file": ".env.staging"})).unwrap();
        assert_eq!(std::fs::read(root.join(".env.staging")).unwrap(), staging.as_bytes());
        ask("env_revert", json!({"project": "shop", "force": true})).unwrap();
        assert_eq!(std::fs::read(root.join(".env")).unwrap(), dev.as_bytes());
        #[cfg(unix)]
        assert_eq!(std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(root.join(".env")).unwrap().permissions()) & 0o777, 0o600);
        assert_eq!(ask("project", json!({"project": "shop"})).unwrap()["vaulted"], json!([]));
        assert!(error("env_revert", json!({"project": "shop"})).contains("no .env file of shop is in the vault"));

        // Or with the values Forge has now, written as export writes them.
        ask("env_vault", json!({"project": "shop", "env": "dev", "replace": "none"})).unwrap();
        ask("env_set", json!({"project": "shop", "env": "dev", "app": "api", "name": "B", "value": "two words"})).unwrap();
        ask("env_revert", json!({"project": "shop", "current": true})).unwrap();
        assert_eq!(std::fs::read_to_string(root.join(".env")).unwrap(), "A=1\nB='two words'\nC=3\nD=4\n");

        // Protected environments need the typed name for their values.
        ask("env_protect", json!({"project": "shop", "env": "staging", "on": true})).unwrap();
        assert!(error("env_export", json!({"project": "shop", "env": "staging"})).contains("type staging"));
        assert!(export("staging", json!({"confirm": "staging"})).is_ok());
        std::fs::write(root.join(".env.staging"), staging).unwrap();
        ask("env_vault", json!({"project": "shop", "env": "staging", "replace": "none"})).unwrap();
        assert_eq!(ask("env_revert_look", json!({"project": "shop"})).unwrap()[0]["protected"], true);
        assert!(error("env_revert", json!({"project": "shop"})).contains("type staging"));
        ask("env_revert", json!({"project": "shop", "confirm": "staging"})).unwrap();
        assert_eq!(std::fs::read(root.join(".env.staging")).unwrap(), staging.as_bytes());
        finished();
    }
}
