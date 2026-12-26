//! What a person is asked before the command line does something for them, in Forge's own words, and which requests of
//! `forge ask` need nobody. A question comes only where it changes something: what an agent could do as well just happens.

use crate::approve::{self, Question, shown};
use crate::model::{ALL_APPS, Button, Env, Project, Step, Store, check_name, list};
use crate::run::{self, Options};
use crate::{api, bypass, clean, detect, dotenv, envfile, net};
use anyhow::{Context, Result, bail};
use serde_json::{Map, Value, json};
use std::collections::BTreeSet;

const RISKY: &str = "It is risky: it may push, undo, delete or deploy.";

fn place(s: &Store, project: &str, env: &str) -> Result<String> {
    let e = s.env(project, env)?;
    Ok(format!("Project {project} in {}, environment {env}{}.", shown(&s.project(project)?.root.display().to_string()), if e.protected { ", which is protected" } else { "" }))
}

/// A command as a person has to see it, with the scripts of package.json that it names, as they are now.
fn command(p: &Project, app: &str, command: &str) -> String {
    let scripts = p.apps.get(app).map(|a| detect::scripts(&p.root, a)).unwrap_or_default();
    let named = scripts.iter().filter(|s| command.split_whitespace().any(|w| w == s.name)).map(|s| format!("\n    {}: {}", shown(&s.name), shown(&s.text)));
    format!("In {}:\n    {}{}", shown(app), shown(command), named.collect::<String>())
}

fn steps(p: &Project, all: &[Step]) -> String {
    let one = |x: &Step| format!("Set-up step \"{}\". {RISKY} {}", shown(&x.name), command(p, &x.app, &x.command));
    all.iter().map(one).collect::<Vec<_>>().join("\n")
}

/// Without bypass mode, and with somebody there to ask. Otherwise the engine decides as it does for an agent.
fn asks(s: &Store) -> bool {
    !bypass::is_on(s) && approve::can_ask(s)
}

/// Bypass mode asked nobody before this. What it did at a terminal with something real is written down, as a press is.
pub fn unasked(s: &mut Store, project: &str, env: &str, what: &str) -> Result<()> {
    let real = if bypass::is_on(s) { run::real_systems(s, project, env)? } else { vec![] };
    if !real.is_empty() {
        bypass::record(s, project, format!("at a terminal, in bypass mode: {what} in {env}, which is connected to {}", real.join(", ")));
    }
    Ok(())
}

#[derive(Clone, Copy, PartialEq)]
pub enum Begin {
    Start,
    Restart,
    /// All set-up steps again, and then a start.
    Init,
}

/// `only`: these apps, or all. `yes`: `--yes` was said, which counts on a server only.
pub fn begin(s: &Store, project: &str, env: &str, how: Begin, only: &[String], yes: bool) -> Result<Option<Question>> {
    let (p, e) = (s.project(project)?, s.env(project, env)?);
    let risky = run::risky_steps(s, project, env, &Options { only: only.to_vec(), restart: how != Begin::Start, ..Default::default() }, how == Begin::Init)?;
    if !e.protected && (risky.is_empty() || !asks(s)) {
        return Ok(None);
    }
    let what = match how { Begin::Start => "Start", Begin::Restart => "Restart", Begin::Init => "Do every set-up step again and start" };
    Ok(Some(Question {
        title: format!("{what} {project} in {env}?"),
        text: [place(s, project, env)?, steps(p, &risky)].join("\n").trim_end().into(),
        typed: e.protected.then(|| env.into()),
        danger: true, project: project.into(), stamp: e.id.clone(), quiet: yes && !e.protected, risky: !risky.is_empty(),
        ..Default::default()
    }))
}

pub fn press(s: &mut Store, project: &str, env: &str, name: &str, yes: bool) -> Result<Option<Question>> {
    let free = !asks(s);
    Ok(press_matters(s, project, env, name, yes)?.filter(|q| q.typed.is_some() || !free))
}

/// The same, also when bypass mode answers it.
pub fn press_matters(s: &mut Store, project: &str, env: &str, name: &str, yes: bool) -> Result<Option<Question>> {
    let (p, e) = (s.project(project)?.clone(), s.env(project, env)?.clone());
    // The press itself says which buttons there are.
    let Some(b) = p.buttons.get(name) else { return Ok(None) };
    let runs = b.app.as_deref().zip(b.command.as_deref());
    let own = run::risky_button(&p, b);
    let risky = if runs.is_none() { run::risky_steps(s, project, env, &Options { only: b.start.clone(), commands: b.commands.clone(), ..Default::default() }, false)? } else { vec![] };
    // One that an agent wrote runs apart from anything real.
    let real = if runs.is_some() && !b.agent { run::real_systems(s, project, env)? } else { vec![] };
    if !e.protected && !own && risky.is_empty() && real.is_empty() {
        return Ok(None);
    }
    let mut text = vec![place(s, project, env)?];
    text.push(match runs {
        Some((app, line)) => command(&p, app, line),
        None => format!("It starts {}.{}", list(b.start.iter()), b.commands.iter().map(|(a, c)| format!("\n{}", command(&p, a, c))).collect::<String>()),
    });
    text.extend(own.then(|| RISKY.into()));
    text.extend((!real.is_empty()).then(|| format!("It reaches real services: {}.", shown(&real.join(", ")))));
    text.extend((!risky.is_empty()).then(|| steps(&p, &risky)));
    Ok(Some(Question {
        title: format!("Press \"{}\" of {project} in {env}?", shown(name)),
        text: text.join("\n"),
        typed: e.protected.then(|| env.into()),
        danger: true, project: project.into(), stamp: e.id, quiet: !e.protected && (yes || (!own && risky.is_empty())), risky: own || !risky.is_empty(),
        ..Default::default()
    }))
}

/// `new`: the app and command to save as the seed first, and whether as the person's own.
pub fn seed(s: &mut Store, project: &str, env: &str, new: Option<(&str, &str, bool)>) -> Result<Option<Question>> {
    let (p, e) = (s.project(project)?.clone(), s.env(project, env)?.clone());
    let real = if asks(s) { run::real_systems(s, project, env)? } else { vec![] };
    let mine = new.is_some_and(|(_, _, mine)| mine);
    if !e.protected && !mine && real.is_empty() {
        return Ok(None);
    }
    let mut text = vec![place(s, project, env)?];
    text.extend(new.map(|(a, c, _)| (a, c)).or(e.seed.as_ref().map(|x| (x.app.as_str(), x.command.as_str()))).map(|(a, c)| command(&p, a, c)));
    text.extend(new.map(|_| "It is saved as the seed of this environment.".into()));
    text.extend(mine.then(|| MINE.into()));
    text.extend((!real.is_empty()).then(|| format!("The environment is connected to real services: {}.", shown(&real.join(", ")))));
    Ok(Some(Question {
        title: format!("{} {project} in {env}?", if mine { "Save this seed as yours and fill the local database of" } else { "Fill the local database of" }),
        text: text.join("\n"),
        typed: e.protected.then(|| env.into()),
        danger: e.protected || !real.is_empty(), project: project.into(), stamp: e.id, quiet: !e.protected,
        ..Default::default()
    }))
}

pub fn shell(s: &mut Store, project: &str, app: &str, env: &str, secrets: bool) -> Result<Option<Question>> {
    let e = s.env(project, env)?.clone();
    let live = run::current(s, project).is_ok_and(|c| c == env);
    let real = if live && asks(s) { run::real_systems(s, project, env)? } else { vec![] };
    if !e.protected && !secrets && real.is_empty() {
        return Ok(None);
    }
    let mut text = vec![place(s, project, env)?];
    text.extend(secrets.then(|| "The shell gets the real values of its variables. Whoever types in that terminal can read them.".into()));
    text.extend((!real.is_empty()).then(|| format!("It reaches real services: {}.", shown(&real.join(", ")))));
    let typed = (e.protected || secrets).then(|| env.to_string());
    Ok(Some(Question { title: format!("Open a shell in {} of {project} in {env}{}?", shown(app), if secrets { ", with its secrets" } else { "" }), text: text.join("\n"), quiet: typed.is_none(), typed, danger: true, project: project.into(), stamp: e.id, ..Default::default() }))
}

const MINE: &str = "Saved as yours, it runs with your secrets from then on, also when an agent runs it.";

/// What to do instead, when a person doesn't want it to be theirs.
pub fn or_as_agent(why: anyhow::Error) -> anyhow::Error {
    anyhow::anyhow!("{why:#}. With --agent it is saved as an agent's: it then runs without your secrets, and nobody is asked")
}

/// Agents may run it from then on, and by its words that matters.
fn unmarked(p: &Project, app: &str, command: &str, risky: bool) -> &'static str {
    let looks = p.apps.get(app).is_some_and(|a| detect::risky(&p.root, a, command));
    if looks && !risky { "\nBy its words it may push, undo, delete or deploy, and it isn't marked as risky, so agents can run it without asking you." } else { "" }
}

pub fn save_button(s: &Store, project: &str, name: &str, b: &Button) -> Result<Option<Question>> {
    let p = s.project(project)?;
    let Some((app, line)) = b.app.as_deref().zip(b.command.as_deref()) else { return Ok(None) };
    if p.buttons.contains_key(name) {
        bail!("there is a button \"{name}\" already");
    }
    Ok(Some(Question { title: format!("Save the button \"{}\" of {project} as yours?", shown(name)), text: format!("{}\n{}\n{MINE}{}", folder(p, project), command(p, app, line), unmarked(p, app, line, b.risky)), project: project.into(), quiet: true, ..Default::default() }))
}

pub fn save_step(s: &Store, project: &str, step: &Step) -> Result<Option<Question>> {
    let p = s.project(project)?;
    let before = p.init.iter().find(|x| x.name == step.name).map(|x| format!("\nIt takes the place of: {}", shown(&x.command)));
    Ok(Some(Question { title: format!("Save the set-up step \"{}\" of {project} as yours?", shown(&step.name)), text: format!("{}\n{}{}\nIt runs before every start that needs it. {MINE}{}", folder(p, project), command(p, &step.app, &step.command), before.unwrap_or_default(), unmarked(p, &step.app, &step.command, step.risky)), project: project.into(), quiet: true, ..Default::default() }))
}

fn folder(p: &Project, project: &str) -> String {
    format!("Project {project} in {}.", shown(&p.root.display().to_string()))
}

/// Removing a button or a step that the person made. One of an agent goes without a question.
pub fn remove_mine(s: &Store, project: &str, kind: &str, name: &str) -> Result<Option<Question>> {
    let p = s.project(project)?;
    let mine = match kind {
        "button" => p.buttons.get(name).is_some_and(|b| !b.agent),
        _ => p.init.iter().any(|x| x.name == name && !x.agent),
    };
    if !mine || !approve::can_ask(s) {
        return Ok(None);
    }
    Ok(Some(Question { title: format!("Remove your {kind} \"{}\" from {project}?", shown(name)), text: folder(p, project), danger: true, project: project.into(), quiet: true, ..Default::default() }))
}

pub fn bypass_on(minutes: u64) -> Question {
    Question {
        title: format!("Turn on bypass mode for {}?", bypass::length(minutes)),
        text: "Until then, agents may run risky commands, buttons and set-up steps, press in environments connected to real services, and run their own commands with the variables. Protected environments, remote databases and secret values stay off limits.".into(),
        typed: Some("bypass".into()), danger: true, ..Default::default()
    }
}

/// `to`: the file, or `None` for standard output. `force`: a file that is there may go.
pub fn export(s: &Store, project: &str, env: &str, app: Option<&str>, to: Option<&std::path::Path>, force: bool) -> Result<Question> {
    let e = s.env(project, env)?;
    let there = to.is_some_and(|f| f.exists());
    let goes = match to {
        Some(file) => format!("They are written to {}.{}", shown(&file.display().to_string()), if there { " The file that is there now is replaced." } else { "" }),
        None => "Whoever ran this command gets them.".into(),
    };
    Ok(Question {
        title: format!("Give out the values of {project} in {env}?"),
        text: format!("{}\nThe real values{}, secrets included. {goes}", place(s, project, env)?, app.map_or(String::new(), |a| format!(" that {} gets", shown(a)))),
        typed: e.protected.then(|| env.into()), danger: true, project: project.into(), stamp: e.id.clone(), quiet: !e.protected && (force || !there),
        ..Default::default()
    })
}

/// What a person types for these environments: the name of the protected one. With several, one name can't stand for
/// all, so it is the project's.
pub fn word<'a>(s: &Store, project: &str, envs: impl Iterator<Item = &'a String>) -> Result<Option<String>> {
    let p = s.project(project)?;
    let guarded: BTreeSet<&String> = envs.filter(|e| p.envs.get(*e).is_some_and(|e| e.protected)).collect();
    Ok(if guarded.len() > 1 { Some(project.into()) } else { guarded.first().map(|e| e.to_string()) })
}

/// Saved values that a command replaces or deletes.
pub struct Lost {
    pub env: String,
    /// Or every app.
    pub app: String,
    pub names: Vec<String>,
}

fn has(e: &Env, app: &str, name: &str) -> bool {
    e.vars.get(app).is_some_and(|own| own.contains_key(name))
}

/// Only for protected environments. It comes also when the new value is the one that is saved: without it, a command
/// would hear that a guess is right.
pub fn lose_values(s: &Store, project: &str, lost: &[Lost], deleted: bool) -> Result<Option<Question>> {
    let p = s.project(project)?;
    let (mut lines, mut envs, mut stamp) = (String::new(), BTreeSet::new(), String::new());
    for x in lost {
        let Some(e) = p.envs.get(&x.env).filter(|e| e.protected) else { continue };
        // Its own only: one for every app stays when an app gets its own.
        let names: Vec<&String> = x.names.iter().filter(|n| has(e, &x.app, n)).collect();
        if !names.is_empty() {
            lines += &format!("\n    {} in {}{}", list(names.into_iter()), x.env, if x.app == ALL_APPS { String::new() } else { format!(", for {}", shown(&x.app)) });
            stamp += &e.id;
            envs.insert(&x.env);
        }
    }
    if envs.is_empty() {
        return Ok(None);
    }
    let (what, are) = if deleted { ("Delete", "deleted") } else { ("Replace", "replaced") };
    Ok(Some(Question {
        title: format!("{what} saved values of {project} in {}?", list(envs.iter().copied())),
        text: format!("{}\nThese are {are}, and Forge keeps no copy of them:{lines}", folder(p, project)),
        typed: word(s, project, envs.into_iter())?, danger: true, project: project.into(), stamp, quiet: true, ..Default::default()
    }))
}

pub fn vault(s: &Store, project: &str, only: Option<&str>, replace: &dotenv::Replace) -> Result<Option<Question>> {
    // The question goes to whoever ran the command, so for a protected environment it goes by names only.
    let look = dotenv::vault_look(s, project, only, true)?;
    if look.files.is_empty() {
        return Ok(None);
    }
    let p = s.project(project)?;
    let files: String = look.files.iter().map(|f| format!("\n    {} to {}{}", shown(&f.path), shown(&f.env), if f.before { ", in place of the one moved before, which is then gone" } else { "" })).collect();
    let lost: Vec<_> = look.conflicts.iter().filter(|c| replace.takes(&c.id) && p.envs.get(&c.env).is_some_and(|e| has(e, &c.app, &c.name))).collect();
    let lines: String = lost.iter().map(|c| format!("\n    {}", c.words())).collect();
    let replaced = if lost.is_empty() { String::new() } else { format!("\nThese saved values are replaced, and Forge keeps no copy of them:{lines}") };
    let typed = word(s, project, lost.iter().map(|c| &c.env))?;
    Ok(Some(Question { title: format!("Move the .env files of {project} into the vault?"), text: format!("{}\nTheir values are sealed into these environments, and the files are deleted from the folder:{files}{replaced}\nforge env revert puts the files back.", folder(p, project)), typed, danger: true, project: project.into(), ..Default::default() }))
}

/// `files`: these, or all.
pub fn revert(s: &Store, project: &str, files: &[String], current: bool, force: bool) -> Result<Question> {
    let p = s.project(project)?;
    let meant = dotenv::stored(s, project, files)?;
    let chosen: Vec<_> = dotenv::revert_look(s, project, current, false)?.into_iter().filter(|f| meant.iter().any(|(path, _)| *path == f.path)).collect();
    let replaced = |f: &dotenv::Stored| f.there && !f.same;
    let lines: String = chosen.iter().map(|f| format!("\n    {}{}{}", shown(&f.path), f.env.as_ref().map_or(String::new(), |e| format!(", of {}", shown(e))), if replaced(f) { ", in place of the other one that is there now" } else { "" })).collect();
    let typed = word(s, project, chosen.iter().filter_map(|f| f.env.as_ref()))?;
    let quiet = typed.is_none() && (force || !chosen.iter().any(replaced));
    Ok(Question { title: format!("Put the .env files of {project} back into its folder?"), text: format!("{}\nThe real values, secrets included, are then in these files{}:{lines}{}", folder(p, project), if current { ", as Forge has them now" } else { "" }, if current { "\nThe files as they were are deleted for good." } else { "" }), typed, danger: true, project: project.into(), quiet, ..Default::default() })
}

/// `yes`: `--yes` was said, which counts on a server only, and never for what can't be made again.
pub fn clean_up(project: Option<&str>, items: &[clean::Item], yes: bool) -> Question {
    let sure = items.iter().any(|i| !i.usual);
    let lines: String = items.iter().take(30).map(|i| format!("\n    {}{}, {} ({})", if i.project.is_empty() { String::new() } else { format!("{}: ", i.project) }, shown(&i.name), clean::size(i.bytes), shown(&i.about))).collect();
    let more = items.len().saturating_sub(30);
    Question {
        title: format!("Delete {} of {}?", clean::size(items.iter().map(|i| i.bytes).sum()), project.unwrap_or("all projects")),
        text: format!("{}{lines}{}", if sure { "Some of it can't be made again:" } else { "Packages and builds come back at the next start:" }, if more > 0 { format!("\n    and {more} more") } else { String::new() }),
        typed: sure.then(|| "delete".into()), danger: true, project: project.unwrap_or_default().into(), quiet: yes && !sure, ..Default::default()
    }
}

/// A change that needs the typed name of the environment. `losing`: what happens.
fn named(s: &Store, project: &str, env: &str, title: String, losing: &str) -> Result<Question> {
    let e: &Env = s.env(project, env)?;
    Ok(Question { title, text: format!("{}\n{losing}", place(s, project, env)?), typed: Some(env.into()), danger: true, project: project.into(), stamp: e.id.clone(), ..Default::default() })
}

/// The name is what a person types before production starts, so a protected environment doesn't get another by itself.
pub fn rename_env(s: &Store, project: &str, env: &str, to: &str) -> Result<Option<Question>> {
    if !s.env(project, env)?.protected {
        return Ok(None);
    }
    named(s, project, env, format!("Rename the protected environment {env} of {project} to {}?", shown(to)), "From then on the new name is the one to type.").map(Some)
}

pub fn unprotect(s: &Store, project: &str, env: &str) -> Result<Question> {
    named(s, project, env, format!("Take the protection off {env} of {project}?"), "It will start and share without asking, for agents too.")
}

pub fn remove_env(s: &Store, project: &str, env: &str) -> Result<Question> {
    named(s, project, env, format!("Delete the environment {env} of {project}?"), "Its values, local data and restore points are deleted for good.")
}

pub fn restore(s: &Store, project: &str, env: &str, name: &str) -> Result<Question> {
    named(s, project, env, format!("Go back to \"{}\" in {env} of {project}?", shown(name)), "The local data it has now is replaced.")
}

pub fn remove(s: &Store, project: &str) -> Result<Question> {
    let p = s.project(project)?;
    let files = if p.vaulted.is_empty() { String::new() } else { format!("\nThese .env files are only in Forge and are deleted with it: {}. To keep them, put them back first: forge env revert {project}", shown(&list(p.vaulted.keys()))) };
    Ok(Question { title: format!("Forget {project}?"), text: format!("{}\nThe values saved for all of its environments are deleted: {}. Its folder and local data stay.{files}", folder(p, project), list(p.envs.keys())), typed: Some(project.into()), danger: true, project: project.into(), ..Default::default() })
}

pub fn move_from_wsl(distribution: &str) -> Question {
    Question { title: format!("Take over the projects of the older Forge in {}?", shown(distribution)), text: "Its buttons, set-up steps and seeds come along as that Forge says, those marked as yours too: they run with your secrets. What it remembered there is deleted afterwards.".into(), danger: true, quiet: true, ..Default::default() }
}

/// `forge serve`, when it lets in more than before. Whoever ran it sees the code.
pub fn serve(s: &Store, pair: bool, home: bool) -> Option<Question> {
    serve_at(s, pair, home.then(net::router).flatten())
}

/// `router`: of the network that is to count as home. It is in the question, so a yes counts for no other network.
fn serve_at(s: &Store, pair: bool, router: Option<net::Router>) -> Option<Question> {
    let on = &s.state.settings;
    let router = router.filter(|r| !on.home.contains(&r.id));
    let mut text = Vec::new();
    text.extend((!on.devices).then(|| "Paired devices can connect to this computer from then on.".to_string()));
    text.extend(router.as_ref().map(|r| format!("{} counts as your home network, so they can connect from there.", network(r))));
    text.extend(pair.then(|| CODE.into()));
    let title = if pair { "Let a new device in?" } else { "Let paired devices connect?" };
    (!text.is_empty()).then(|| Question { title: title.into(), text: text.join("\n"), danger: true, here_only: true, stamp: router.map_or(String::new(), |r| r.id), quiet: true, ..Default::default() })
}
fn network(r: &net::Router) -> String {
    format!("The network this computer is on now (router {})", shown(&r.address))
}
const CODE: &str = "Whoever ran this command gets a code. The device that uses it, within ten minutes, can do everything you can do in the Forge window, also answer questions like this one.";

// ---- forge ask ----

/// Requests that need nobody: they look, or an agent may do them anyway.
const OPEN: [&str; 50] = [
    "job", "overview", "project", "status", "bypass", "activity", "ports", "usage", "limits", "running", "logs", "folders", "agents", "devices", "settings", "older", "computers", "shell_command",
    "clean_look", "env_import_look", "env_vault_look", "env_revert_look", "forward",
    "code_places", "code_changes", "code_diff", "code_tree", "code_file", "code_find",
    "add", "look_in", "import", "stop", "press_stop", "save", "share", "unshare", "login", "orbit_connect", "orbit_forget", "limits_set", "project_limits_set", "run_in", "connect_wsl", "sync", "open", "close_here",
    "env_add", "env_service", "env_aws",
];
/// These say who asks. From here it is an agent, unless a person says otherwise.
const SAYS_WHO: [&str; 6] = ["press", "seed", "button_set", "button_remove", "step_set", "step_remove"];
/// These tell a person which saved values are the same. A command never hears that about a protected environment.
const COMPARES: [&str; 5] = ["env_import_look", "env_import", "env_vault_look", "env_vault", "env_revert_look"];

/// A request as `forge ask` gives it. What isn't known to be harmless waits for a person, however it is written: it is
/// judged after it was read, and what stands for a person's word goes along only when one has said yes.
pub fn request(s: &mut Store, computer: Option<&str>, op: &str, args: &str) -> Result<Value> {
    let Value::Object(given) = serde_json::from_str(args).context("the arguments have to be JSON")? else { bail!("the arguments have to be a JSON object") };
    let yes = approve::person(s, |s| judge(s, computer, op, &given))?;
    api::from_window(computer, op, &Value::Object(send(op, given, yes.as_ref())))
}

/// What goes on to the engine. `yes`: the question a person agreed to, if there was one.
fn send(op: &str, mut args: Map<String, Value>, yes: Option<&Question>) -> Map<String, Value> {
    args.remove("confirm");
    args.remove("confirm_risky");
    if yes.is_some_and(|q| q.risky) {
        args.insert("confirm_risky".into(), true.into());
    }
    if let Some(word) = yes.and_then(|q| q.typed.clone()).filter(|_| op != "bypass_set") {
        args.insert("confirm".into(), word.into());
    }
    if SAYS_WHO.contains(&op) {
        args.insert("agent".into(), yes.is_none().into());
    }
    if COMPARES.contains(&op) {
        args.insert("agent".into(), true.into());
    }
    args
}

/// The question that a request needs, or none. An error says that it is nothing for the command line at all.
fn judge(s: &mut Store, computer: Option<&str>, op: &str, a: &Map<String, Value>) -> Result<Option<Question>> {
    let text = |key: &str| a.get(key).and_then(Value::as_str);
    let get = |key: &str| text(key).with_context(|| format!("\"{key}\" is missing"));
    let is = |key: &str| a.get(key).and_then(Value::as_bool) == Some(true);
    let said = |key: &str| a.get(key).is_some_and(|v| !v.is_null() && *v != false);
    let names = |key: &str| a.get(key).and_then(Value::as_array).into_iter().flatten().filter_map(|v| v.as_str().map(String::from)).collect::<Vec<_>>();
    // Somebody's word is claimed: the typed name, or a yes to something risky.
    let claims = said("confirm") || said("confirm_risky");
    let here = computer.is_none();
    if ["approvals", "approve"].contains(&op) {
        bail!("questions are answered in the Forge window or on a paired device, never from the command line");
    }
    if OPEN.contains(&op) {
        return Ok(None);
    }
    if let Some(why) = api::here_only(op).filter(|_| !here) {
        bail!("{why}");
    }
    // An older Forge at the other end doesn't look who asks for the last two.
    let as_agent = SAYS_WHO.contains(&op) && a.get("agent") != Some(&json!(false)) && (here || !(op == "step_remove" || said("instead_of")));
    let other = |word: Option<&str>| other(s, computer, op, a, word).map(Some);
    match op {
        "start" | "init" if !claims => Ok(None),
        _ if as_agent && !claims => Ok(None),
        "start" if here => begin(s, get("project")?, get("env")?, if is("restart") { Begin::Restart } else { Begin::Start }, &names("only"), false),
        "init" if here => begin(s, get("project")?, get("env")?, Begin::Init, &[], false),
        // The engine takes the script when both are there.
        "press" if here && text("script").is_none() => press(s, get("project")?, get("env")?, get("name")?, false),
        "start" | "init" | "press" => other(text("env").filter(|_| said("confirm"))),
        "seed" => other(text("confirm")),
        // Off only takes rights away.
        "bypass_set" if a.get("minutes").is_none_or(Value::is_null) && !is("on") => Ok(None),
        "bypass_set" if here => Ok(Some(bypass_on(a.get("minutes").and_then(Value::as_u64).unwrap_or(bypass::USUAL_MINUTES)))),
        "bypass_set" => other(Some("bypass")),
        // What can be made again, of one project.
        "clean" if !said("confirm") && text("of").is_some() => Ok(None),
        "clean" => other(said("confirm").then_some("delete")),
        "env_export" if here => export(s, get("project")?, get("env")?, text("app"), None, true).map(Some),
        "env_vault" if here => vault(s, get("project")?, text("env"), &dotenv::Replace::from_json(a.get("replace").unwrap_or(&Value::Null))?),
        "env_revert" if here => revert(s, get("project")?, &text("file").map(String::from).into_iter().collect::<Vec<_>>(), is("current"), is("force")).map(Some),
        "env_revert" => other(text("confirm")),
        "env_set" | "env_unset" | "env_import" => lose(s, computer, op, a),
        "env_rename" if here => rename_env(s, get("project")?, get("env")?, get("to")?),
        "env_protect" if is("on") => Ok(None),
        "env_protect" if here => unprotect(s, get("project")?, get("env")?).map(Some),
        "env_remove" if here => remove_env(s, get("project")?, get("env")?).map(Some),
        "restore" if here => restore(s, get("project")?, get("env")?, get("name")?).map(Some),
        "remove" if here => remove(s, get("project")?).map(Some),
        "env_export" => other(text("env").filter(|_| said("confirm"))),
        "env_protect" | "env_remove" | "restore" => other(Some(get("env")?)),
        "remove" => other(Some(get("project")?)),
        "move_from_wsl" if here => Ok(Some(move_from_wsl(get("distribution")?))),
        "home" => {
            let (q, router) = (other(None)?, net::router());
            Ok(q.map(|q| Question { text: router.iter().fold(q.text, |t, r| format!("{t}\n{}.", network(r))), stamp: router.map_or(String::new(), |r| r.id), ..q }))
        }
        _ => other(None),
    }
}

/// A request that saves or deletes values, for the ones of a protected environment that are lost by it.
fn lose(s: &Store, computer: Option<&str>, op: &str, a: &Map<String, Value>) -> Result<Option<Question>> {
    let text = |key: &str| a.get(key).and_then(Value::as_str);
    // Without these the engine says what is missing.
    let (Some(project), Some(env)) = (text("project"), text("env")) else { return Ok(None) };
    let (app, deleted) = (text("app").unwrap_or(ALL_APPS), op == "env_unset");
    let names: Vec<String> = if op == "env_import" {
        let replace = dotenv::Replace::from_json(a.get("replace").unwrap_or(&Value::Null))?;
        envfile::parse(text("text").unwrap_or_default()).into_keys().filter(|n| replace.takes(n)).collect()
    } else {
        text("name").map(String::from).into_iter().collect()
    };
    if names.is_empty() {
        return Ok(None);
    }
    if computer.is_none() {
        return lose_values(s, project, &[Lost { env: env.into(), app: app.into(), names }], deleted);
    }
    let there = api::from_window(computer, "project", &json!({"project": project}))?;
    let saved = saved_there(&there, env, app);
    let names: Vec<String> = names.into_iter().filter(|n| saved.contains(n)).collect();
    if names.is_empty() {
        return Ok(None);
    }
    let q = other(s, computer, op, a, Some(env))?;
    Ok(Some(Question { text: format!("{}\nThese are {}, and Forge keeps no copy of them: {}", q.text, if deleted { "deleted" } else { "replaced" }, list(names.iter())), ..q }))
}

/// The names that an app has for itself in an environment of a paired computer, when it is protected. `there`: its project.
fn saved_there(there: &Value, env: &str, app: &str) -> Vec<String> {
    let of = there["envs"].as_array().into_iter().flatten().filter(|e| e["env"] == env && e["protected"] == true);
    let variables = of.flat_map(|e| e["variables"].as_array().into_iter().flatten());
    variables.filter(|v| v["app"] == app).filter_map(|v| v["name"].as_str().map(String::from)).collect()
}

/// Any other request, shown with everything it says. `word`: what has to be typed.
fn other(s: &Store, computer: Option<&str>, op: &str, a: &Map<String, Value>, word: Option<&str>) -> Result<Question> {
    let what = match op {
        "start" => "Start a project",
        "init" => "Do every set-up step again and start a project",
        "press" => "Press this as you",
        "seed" => "Fill a local database as you",
        "button_set" => "Save a button as yours",
        "button_remove" => "Remove a button of yours",
        "step_set" => "Save a set-up step as yours",
        "step_remove" => "Remove a set-up step of yours",
        "bypass_set" => "Turn on bypass mode",
        "clean" => "Clean up",
        "env_set" | "env_import" => "Replace saved values of a protected environment",
        "env_unset" => "Delete a saved value of a protected environment",
        "env_export" => "Give out the values of an environment",
        "env_vault" => "Move .env files into the vault",
        "env_revert" => "Put .env files with their values back into the folder",
        "env_rename" => "Rename an environment",
        "env_protect" => "Take the protection off an environment",
        "env_remove" => "Delete an environment for good",
        "restore" => "Replace local data with a restore point",
        "remove" => "Forget a project",
        "move_from_wsl" => "Take over the projects of an older Forge",
        "remove_device" => "Remove a paired device",
        "forget" => "Forget a paired computer",
        "agent" | "code_send" => "Give a coding agent a job in your name",
        "offer" => "Let a new device in",
        "pair" => "Pair this computer with another one",
        "home" => "Change which networks count as your home",
        "device_access" => "Change whether paired devices can connect",
        // Nobody is asked about something Forge has no words for.
        _ => bail!("this version of Forge doesn't know \"{op}\""),
    };
    if let Some(word) = word.filter(|w| !["bypass", "delete"].contains(w)) {
        check_name("typed", word)?;
    }
    let say = |key: &str| a.get(key).and_then(Value::as_str);
    let far = computer.map(|c| shown(s.state.computers.get(c).map_or(c, |c| &c.name)));
    let mut text = vec![match &far {
        Some(name) => format!("A command asks for this on {name}."),
        None => "A command asks for this.".into(),
    }];
    text.extend((op == "offer").then(|| CODE.into()));
    text.extend(a.iter().filter(|(k, _)| !["confirm", "confirm_risky", "agent"].contains(&k.as_str())).map(|(k, v)| {
        let value = match v.as_str() { _ if ["code", "value", "text"].contains(&k.as_str()) => "(not shown)".into(), Some(t) => shown(t), None => shown(&v.to_string()) };
        format!("    {}: {value}", shown(k))
    }));
    if let (None, Some(p), Some(app), Some(script)) = (computer, say("project").and_then(|p| s.state.projects.get(p)), say("app"), say("script")) {
        text.push(command(p, app, script));
    }
    let name = |key: &str| say(key).and_then(|k| s.state.devices.get(k).map(|d| &d.name).or(s.state.computers.get(k).map(|c| &c.name)));
    text.extend(name("key").map(|n| format!("That is {}.", shown(n))));
    Ok(Question {
        title: format!("{what}{}?", far.map_or(String::new(), |n| format!(", on {n}"))), text: text.join("\n"),
        typed: word.map(String::from), danger: true, quiet: word.is_none(), risky: a.get("confirm_risky") == Some(&json!(true)),
        here_only: ["offer", "pair", "device_access", "home", "remove_device"].contains(&op),
        project: say("project").filter(|p| computer.is_none() && s.state.projects.contains_key(*p)).unwrap_or_default().into(),
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vault::Vault;
    use std::ops::{Deref, DerefMut};

    /// A Forge in a folder of its own, on a computer with the app, so somebody can always be asked.
    struct Own(Store);
    impl Deref for Own {
        type Target = Store;
        fn deref(&self) -> &Store {
            &self.0
        }
    }
    impl DerefMut for Own {
        fn deref_mut(&mut self) -> &mut Store {
            &mut self.0
        }
    }
    impl Drop for Own {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.0.dir).ok();
        }
    }
    fn store() -> Own {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let state = json!({
            "settings": {"app": "forge-app"},
            "projects": {"shop": {"root": "/nowhere/shop", "apps": {"api": {"dir": ".", "run": "npm start", "image": "node:24"}, "web": {"dir": ".", "run": "npm start", "image": "node:24"}},
                "envs": {"live": {"id": "aa", "protected": true}, "demo": {"id": "bb"}}, "vaulted": {},
                "init": [{"name": "Reset", "app": "api", "command": "reset it", "risky": true}],
                "buttons": {"Mine": {"app": "api", "command": "npm run x"}, "Theirs": {"app": "api", "command": "npm run x", "agent": true}, "Push": {"app": "api", "command": "git push", "agent": true, "risky": true}, "Web": {"start": ["web"]}, "Both": {"start": ["api", "web"]}}}},
            "computers": {"far": {"name": "Desk", "addresses": []}},
        });
        let dir = std::env::temp_dir().join(format!("forge-ask-test-{}-{}", std::process::id(), NEXT.fetch_add(1, std::sync::atomic::Ordering::SeqCst)));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("state.json"), state.to_string()).unwrap();
        Own(Store { dir, state: serde_json::from_value(state).unwrap(), vault: Vault::with_key(&"07".repeat(32)).unwrap() })
    }

    /// As it arrives: the text of a command line, read as JSON.
    fn read(args: &str) -> Map<String, Value> {
        serde_json::from_str(args).unwrap()
    }
    fn judged(computer: Option<&str>, op: &str, args: &str) -> Result<Option<Question>> {
        judge(&mut store(), computer, op, &read(args))
    }
    fn typed(computer: Option<&str>, op: &str, args: &str) -> Option<String> {
        judged(computer, op, args).unwrap().unwrap_or_else(|| panic!("{op} {args} asks nobody")).typed
    }

    #[test]
    fn a_word_that_only_a_person_has_is_found_however_it_is_written() {
        for args in [r#"{"project":"shop","env":"live","confirm":"live"}"#, r#"{"project":"shop","env":"live","\u0063onfirm":"live"}"#, r#"{"project":"shop","env":"live","confirm":"no","confirm":"live"}"#] {
            for op in ["start", "init"] {
                assert_eq!(typed(None, op, args).as_deref(), Some("live"), "{op} {args}");
                assert_eq!(typed(Some("far"), op, args).as_deref(), Some("live"), "{op} {args}");
            }
            // Nobody was asked: the word doesn't go along, so the engine refuses.
            assert!(!send("start", read(args), None).contains_key("confirm"));
        }
        let risky = r#"{"project":"shop","env":"demo","confirm\u005frisky":true}"#;
        assert!(judged(None, "start", risky).unwrap().unwrap().text.contains("reset it"));
        assert!(judged(Some("far"), "start", risky).unwrap().is_some());
        assert!(!send("start", read(risky), None).contains_key("confirm_risky"));
        // Deeper inside it means nothing to the engine, so it is no claim either.
        assert!(judged(None, "start", r#"{"project":"shop","env":"live","only":[{"confirm":"live"}]}"#).unwrap().is_none());
        // A yes counts for what the question said, whatever else was claimed.
        let q = judged(None, "start", r#"{"project":"shop","env":"live","confirm":"live"}"#).unwrap().unwrap();
        let sent = send("start", read(r#"{"project":"shop","env":"live"}"#), Some(&q));
        assert_eq!((&sent["confirm"], &sent["confirm_risky"]), (&json!("live"), &json!(true)));
        assert!(!send("start", read(risky), Some(&Question::default())).contains_key("confirm_risky"));
    }

    #[test]
    fn what_is_not_on_the_list_needs_a_person() {
        assert_eq!(typed(None, "bypass_set", r#"{"on":true}"#).as_deref(), Some("bypass"));
        assert_eq!(typed(Some("far"), "bypass_set", r#"{"minutes":9}"#).as_deref(), Some("bypass"));
        assert_eq!(typed(None, "bypass_set", r#"{"minutes":"x"}"#).as_deref(), Some("bypass"));
        assert!(judged(None, "bypass_set", r#"{"minutes":null}"#).unwrap().is_none());
        assert_eq!(typed(None, "env_export", r#"{"project":"shop","env":"live"}"#).as_deref(), Some("live"));
        assert_eq!(typed(None, "env_export", r#"{"project":"shop","env":"demo"}"#), None);
        assert_eq!(typed(None, "env_protect", r#"{"project":"shop","env":"live","on":false}"#).as_deref(), Some("live"));
        assert!(judged(None, "env_protect", r#"{"project":"shop","env":"demo","on":true}"#).unwrap().is_none());
        assert_eq!(typed(None, "env_rename", r#"{"project":"shop","env":"live","to":"test"}"#).as_deref(), Some("live"));
        assert!(judged(None, "env_rename", r#"{"project":"shop","env":"demo","to":"test"}"#).unwrap().is_none());
        assert_eq!(typed(None, "remove", r#"{"project":"shop"}"#).as_deref(), Some("shop"));
        assert_eq!(typed(None, "clean", r#"{"ids":["a"]}"#), None);
        assert_eq!(typed(None, "clean", r#"{"of":"shop","ids":["a"],"confirm":"delete"}"#).as_deref(), Some("delete"));
        assert!(judged(None, "clean", r#"{"of":"shop","ids":["a"]}"#).unwrap().is_none());
        for op in ["offer", "pair", "device_access", "home", "remove_device"] {
            assert!(judged(None, op, "{}").unwrap().unwrap().here_only, "{op}");
            assert!(judged(Some("far"), op, "{}").is_err(), "{op}");
        }
        assert!(!judged(None, "pair", r#"{"code":"forge:secret"}"#).unwrap().unwrap().text.contains("secret"));
        for op in ["forget", "agent", "code_send", "move_from_wsl", "env_vault"] {
            assert!(judged(None, op, r#"{"key":"far","project":"shop","distribution":"U"}"#).map(|q| q.is_some() || op == "env_vault").unwrap(), "{op}");
        }
        // Never from a command line, and nothing Forge has no words for.
        for op in ["approve", "approvals", "save_file", "open_page", "terminal", "Start", "", "start "] {
            for computer in [None, Some("far")] {
                assert!(judged(computer, op, r#"{"id":1,"yes":true}"#).is_err(), "{op}");
            }
        }
        for op in ["overview", "logs", "stop", "env_set", "forward", "code_places", "code_find"] {
            assert!(judged(None, op, "{}").unwrap().is_none(), "{op}");
        }
    }

    #[test]
    fn a_saved_value_of_a_protected_environment_is_lost_only_after_a_yes() {
        let s = &mut *store();
        s.change(|state, vault| {
            let live = state.env_mut("shop", "live")?;
            live.set(vault, ALL_APPS, "KEY", "s3cret")?;
            live.set(vault, "api", "OWN", "s3cret")?;
            state.env_mut("shop", "demo")?.set(vault, ALL_APPS, "KEY", "s3cret")
        }).unwrap();
        let mut asked = |op: &str, args: Value| judge(s, None, op, args.as_object().unwrap()).unwrap();
        // The same question for a right guess and for a wrong one, and never with a value in it.
        let set = |value: &str| json!({"project": "shop", "env": "live", "name": "KEY", "value": value});
        let q = asked("env_set", set("s3cret")).unwrap();
        assert_eq!((q.typed.as_deref(), &q), (Some("live"), &asked("env_set", set("guess")).unwrap()));
        assert!(q.text.contains("    KEY in live") && !q.text.contains("s3cret"), "{}", q.text);
        let import = |replace: Value| json!({"project": "shop", "env": "live", "app": "api", "text": "KEY=new-one\nOWN=x\nNEW=1", "replace": replace});
        let q = asked("env_import", import(json!("all"))).unwrap();
        assert!(q.text.contains("    OWN in live, for api") && !q.text.contains("KEY") && !q.text.contains("NEW") && !q.text.contains("new-one"));
        assert!(asked("env_import", import(json!(["OWN"]))).unwrap().text.contains("    OWN in live"));
        assert!(asked("env_unset", json!({"project": "shop", "env": "live", "app": "api", "name": "OWN"})).unwrap().title.starts_with("Delete"));
        // Nothing is lost by these.
        for (op, args) in [
            ("env_import", import(json!("none"))), ("env_import", import(Value::Null)), ("env_import", import(json!(["NEW"]))),
            ("env_set", json!({"project": "shop", "env": "live", "name": "OWN", "value": "x"})),
            // The one for every app stays beside it.
            ("env_set", json!({"project": "shop", "env": "live", "app": "api", "name": "KEY", "value": "x"})),
            ("env_unset", json!({"project": "shop", "env": "live", "app": "api", "name": "KEY"})),
            ("env_set", json!({"project": "shop", "env": "demo", "name": "KEY", "value": "x"})),
            ("env_unset", json!({"project": "shop", "env": "demo", "name": "KEY"})),
        ] {
            assert_eq!(asked(op, args.clone()), None, "{op} {args}");
        }
        // On a paired computer, by what it says about its project.
        let there = json!({"envs": [{"env": "live", "protected": true, "variables": [{"app": "*", "name": "KEY"}, {"app": "api", "name": "OWN"}]}, {"env": "demo", "protected": false, "variables": [{"app": "*", "name": "KEY"}]}]});
        assert_eq!((saved_there(&there, "live", "api"), saved_there(&there, "live", "*"), saved_there(&there, "demo", "*")), (vec!["OWN".to_string()], vec!["KEY".to_string()], vec![]));
        let far = other(s, Some("far"), "env_set", set("s3cret").as_object().unwrap(), Some("live")).unwrap();
        assert!(far.text.contains("KEY") && !far.text.contains("s3cret"));
        assert!(send("env_import_look", read(r#"{"agent":false}"#), None)["agent"] == true);
    }

    #[test]
    fn what_goes_with_a_project_and_its_files_is_said() {
        let s = &mut *store();
        let root = s.dir.join("shop");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join(".env.live"), "KEY=new\nMORE=1\n").unwrap();
        s.change(|state, vault| {
            state.projects.get_mut("shop").unwrap().root = root.clone();
            state.env_mut("shop", "live")?.set(vault, "api", "KEY", "old")
        }).unwrap();
        assert!(!remove(s, "shop").unwrap().text.contains(".env"));
        let args = |replace: &str| json!({"project": "shop", "replace": replace}).as_object().unwrap().clone();
        let keeps = judge(s, None, "env_vault", &args("none")).unwrap().unwrap();
        assert!(keeps.typed.is_none() && !keeps.text.contains("replaced"));
        let q = judge(s, None, "env_vault", &args("all")).unwrap().unwrap();
        assert!(q.typed.as_deref() == Some("live") && q.text.contains("    KEY in live, api") && !q.text.contains("MORE"), "{}", q.text);
        dotenv::vault(s, "shop", None, &dotenv::Replace::All, true).unwrap();
        assert!(remove(s, "shop").unwrap().text.contains("only in Forge and are deleted with it: .env.live"));
        std::fs::write(root.join(".env.live"), "KEY=other\n").unwrap();
        assert!(vault(s, "shop", None, &dotenv::Replace::None).unwrap().unwrap().text.contains(".env.live to live, in place of the one moved before, which is then gone"));
        assert!(revert(s, "shop", &[], true, false).unwrap().text.contains("as they were are deleted for good"));
        assert!(!revert(s, "shop", &[], false, false).unwrap().text.contains("deleted"));
        // The word that `--computer` was given is the one to type, as for an export.
        assert_eq!(typed(Some("far"), "env_revert", r#"{"project":"shop","confirm":"live"}"#).as_deref(), Some("live"));
    }

    #[test]
    fn the_home_network_is_the_one_in_the_question() {
        let s = &mut *store();
        let at = |id: &str| Some(net::Router { id: id.into(), address: "192.168.1.1".into() });
        let q = serve_at(s, false, at("aa:bb")).unwrap();
        assert!(q.text.contains("(router 192.168.1.1)") && Some(&q) != serve_at(s, false, at("cc:dd")).as_ref());
        s.change(|state, _| { state.settings.home.push("aa:bb".into()); state.settings.devices = true; Ok(()) }).unwrap();
        assert_eq!(serve_at(s, false, at("aa:bb")), None);
    }

    #[test]
    fn what_bypass_mode_let_through_at_a_terminal_is_written_down() {
        let s = &mut *store();
        s.change(|state, _| { state.env_mut("shop", "demo")?.aws_profile = Some("work".into()); Ok(()) }).unwrap();
        unasked(s, "shop", "demo", "opened a shell in api").unwrap();
        assert!(s.state.activity.is_empty(), "only in bypass mode");
        bypass::set(s, Some(5), "a test").unwrap();
        unasked(s, "shop", "demo", "opened a shell in api").unwrap();
        assert!(s.state.activity.last().unwrap().what.starts_with("at a terminal, in bypass mode: opened a shell in api in demo, which is connected to AWS"));
        s.change(|state, _| { state.env_mut("shop", "demo")?.aws_profile = None; Ok(()) }).unwrap();
        let before = s.state.activity.len();
        unasked(s, "shop", "demo", "opened a shell in api").unwrap();
        assert_eq!(s.state.activity.len(), before);
    }

    #[test]
    fn from_the_command_line_it_is_an_agent_who_presses_and_saves() {
        for op in SAYS_WHO {
            let args = r#"{"project":"shop","env":"demo","name":"Mine","button":{}}"#;
            assert!(judged(None, op, args).unwrap().is_none(), "{op}");
            assert_eq!(send(op, read(args), None)["agent"], true);
            // Somebody says it is a person: then one is asked, unless it is the same for both.
            let person = r#"{"project":"shop","env":"live","name":"Mine","button":{},"\u0061gent":false}"#;
            assert!(judged(None, op, person).unwrap().is_some(), "{op}");
            assert_eq!(send(op, read(person), None)["agent"], true);
            assert_eq!(send(op, read(person), Some(&Question::default()))["agent"], false);
        }
        // What an older Forge at the other end would do for anybody.
        assert!(judged(Some("far"), "step_remove", r#"{"name":"Mine"}"#).unwrap().is_some());
        assert!(judged(Some("far"), "button_set", r#"{"name":"New","instead_of":"Mine"}"#).unwrap().is_some());
        assert!(judged(Some("far"), "button_set", r#"{"name":"New"}"#).unwrap().is_none());
    }

    #[test]
    fn a_question_comes_only_where_a_person_makes_a_difference() {
        let s = &mut *store();
        assert_eq!(press(s, "shop", "demo", "Mine", false).unwrap(), None);
        assert_eq!(press(s, "shop", "demo", "Theirs", false).unwrap(), None);
        assert_eq!(press(s, "shop", "live", "Theirs", false).unwrap().unwrap().typed.as_deref(), Some("live"));
        let push = press(s, "shop", "demo", "Push", true).unwrap().unwrap();
        assert!(push.typed.is_none() && push.text.contains("git push") && push.text.contains("may push"));
        // An environment that reaches something real: a person's button gets there, an agent's runs apart from it.
        s.change(|state, _| { state.env_mut("shop", "demo")?.aws_profile = Some("work".into()); Ok(()) }).unwrap();
        assert!(press(s, "shop", "demo", "Mine", false).unwrap().unwrap().text.contains("real services: AWS"));
        assert_eq!(press(s, "shop", "demo", "Theirs", false).unwrap(), None);
        assert!(seed(s, "shop", "demo", None).unwrap().is_some());
        for how in [Begin::Start, Begin::Restart, Begin::Init] {
            assert!(begin(s, "shop", "demo", how, &[], false).unwrap().unwrap().text.contains("reset it"));
        }
        // The step is the api's, so only a start of the api runs it.
        assert_eq!(begin(s, "shop", "demo", Begin::Start, &["web".into()], false).unwrap(), None);
        assert_eq!(press(s, "shop", "demo", "Web", false).unwrap(), None);
        assert!(press(s, "shop", "demo", "Both", false).unwrap().unwrap().risky);
        assert!(!begin(s, "shop", "live", Begin::Start, &["web".into()], false).unwrap().unwrap().risky);
        assert_eq!(save_button(s, "shop", "Start", &Button { start: vec!["api".into()], ..Default::default() }).unwrap(), None);
        assert!(remove_mine(s, "shop", "button", "Mine").unwrap().is_some());
        assert_eq!(remove_mine(s, "shop", "button", "Theirs").unwrap(), None);
    }
}
