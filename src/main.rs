use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use forge::model::{ALL_APPS, Button, Place, Step, Store, Tunnel, check_name, check_variable, list};
use forge::run::{self, Options, Status};
use forge::ask::{self, Begin};
use forge::{api, approve, aws, bypass, clean, detect, docker, dotenv, envfile, import, keep, link, mcp, moving, power, services, share};
use std::collections::BTreeSet;
use std::io::{IsTerminal, Read, Write};
use std::path::PathBuf;

#[derive(Parser)]
#[command(name = "forge", version, about = "Pick a project, pick an environment, press start.")]
struct Cli {
    #[command(subcommand)]
    command: Do,
}

#[derive(Subcommand)]
enum Do {
    /// Add a project folder; its apps are detected
    Add { path: PathBuf, #[arg(long)] name: Option<String>, /// Only these apps, comma separated
        #[arg(long, value_delimiter = ',')] only: Vec<String> },
    /// Bring projects in: a folder with one or many, or a git address to clone. Variables in .env files become environments
    Import { what: String, /// Folder for the clone; next to your other projects when left out
        #[arg(long)] into: Option<PathBuf>, #[arg(long)] name: Option<String>, /// Only these apps, comma separated
        #[arg(long, value_delimiter = ',')] only: Vec<String>, /// Leave the .env files alone
        #[arg(long)] no_variables: bool, /// All projects found in the folder, not only one
        #[arg(long)] all: bool },
    /// Free disk space: packages, build output and caches that can be made again. Everything else stays
    Clean { project: Option<String>, /// Don't ask. For all projects at once, only where the Forge app isn't installed
        #[arg(long)] yes: bool, /// Something more to delete, by its name in the list
        #[arg(long)] also: Vec<String> },
    /// Do all set-up steps of a project again and start it
    Init { project: String, env: Option<String>, /// Say yes to risky set-up steps. Where the Forge app is installed, it asks all the same
        #[arg(long)] yes: bool },
    /// Add or change a set-up step: what a fresh clone needs before its apps can start
    Step { project: String, name: String, #[arg(long, required_unless_present = "remove")] app: Option<String>, #[arg(long, required_unless_present = "remove")] command: Option<String>, /// Files and folders it makes, comma separated
        #[arg(long, value_delimiter = ',')] makes: Vec<String>, /// Files it reads: it runs again when they change
        #[arg(long, value_delimiter = ',')] from: Vec<String>, /// It works the computer hard: limited on power saver or while gaming
        #[arg(long)] heavy: bool, /// It may push, undo, delete or deploy: a person says yes every time
        #[arg(long)] risky: bool, /// Save it as an agent's: it runs without your secrets, and nobody is asked
        #[arg(long)] agent: bool, #[arg(long)] remove: bool },
    /// Projects and their environments
    List,
    /// Start a project, or switch it to another environment
    Start { project: String, env: Option<String>, #[arg(long, value_delimiter = ',')] only: Vec<String>, /// Say yes to risky set-up steps. Where the Forge app is installed, it asks all the same
        #[arg(long)] yes: bool, /// With the CPU and memory limits, whatever the power
        #[arg(long)] limited: bool },
    /// Start again with the newest settings
    Restart { project: String, /// Say yes to risky set-up steps. Where the Forge app is installed, it asks all the same
        #[arg(long)] yes: bool },
    /// Stop a project; its local data stays
    Stop { project: String },
    /// What runs, with each part's CPU and memory
    Status { project: Option<String> },
    /// A terminal in an app's container, without secrets unless you ask for them
    Shell { project: String, app: String, env: Option<String>, /// The real values too: you type the environment's name for them
        #[arg(long)] secrets: bool, /// It works the computer hard: limited on power saver or while gaming
        #[arg(long)] heavy: bool, /// With the CPU and memory limits, whatever the power
        #[arg(long)] limited: bool },
    /// The CPU and memory heavy work gets on power saver or while gaming, and whether that is now
    Limits { project: Option<String>, #[arg(long)] cpus: Option<f64>, #[arg(long)] memory: Option<String>, /// Limit on power saver: on or off
        #[arg(long)] power_saver: Option<Switch>, /// Limit while Orbit says you are gaming: on or off
        #[arg(long)] gaming: Option<Switch>, /// With a project: back to the usual limits
        #[arg(long)] usual: bool },
    /// Orbit tells Forge when you are gaming
    #[command(subcommand)]
    Orbit(OrbitDo),
    /// Output of an app or service, with secrets hidden
    Logs { project: String, part: String, #[arg(short = 'n', long, default_value_t = 100)] lines: usize, #[arg(long)] errors: bool },
    /// Environments: create, fill, compare
    #[command(subcommand)]
    Env(EnvDo),
    /// What can be done with one press: the buttons, and the scripts of each app
    Buttons { project: String },
    /// Make a button: apps to start together, or a command that runs once
    Button { project: String, name: String, /// Apps to start, comma separated
        #[arg(long, value_delimiter = ',')] start: Vec<String>, /// Another start command than usual: app=command
        #[arg(long = "with", requires = "start")] with: Vec<String>, /// App whose code the command uses
        #[arg(long, requires = "command", conflicts_with = "start")] app: Option<String>, #[arg(long, requires = "app")] command: Option<String>, #[arg(long, default_value = "")] about: String, /// It works the computer hard: limited on power saver or while gaming
        #[arg(long)] heavy: bool, /// It may push, undo, delete or deploy: a person says yes every time
        #[arg(long)] risky: bool, /// Save it as an agent's: its command runs without your secrets, and nobody is asked
        #[arg(long)] agent: bool, #[arg(long)] remove: bool },
    /// Do what a button does
    Press { project: String, button: String, env: Option<String>, /// Say yes when it is risky. Where the Forge app is installed, it asks all the same
        #[arg(long)] yes: bool, /// With the CPU and memory limits, whatever the power
        #[arg(long)] limited: bool },
    /// Fill the local database; the command is saved and replayed next time
    Seed { project: String, env: String, #[arg(long, requires = "command")] app: Option<String>, #[arg(long, requires = "app")] command: Option<String>, /// Save it as an agent's: it runs without your secrets
        #[arg(long, requires = "command")] agent: bool },
    /// Save a restore point of an environment's local data
    Save { project: String, env: String, name: String },
    /// Go back to a restore point
    Restore { project: String, env: String, name: String },
    /// Share a running app with your Tailscale devices, or with --public with anyone who has the link and its passcode
    Share { project: String, app: String, #[arg(long)] public: bool, /// Apps this one calls from the browser, such as its API
        #[arg(long, value_delimiter = ',')] with: Vec<String>, #[arg(long, default_value_t = 60)] minutes: u64 },
    /// Close every link of a project
    Unshare { project: String },
    /// Sign in to AWS and hand the new credentials to the running apps
    Login { project: String, env: String },
    /// Write forge.toml, so teammates get the same setup (no secrets)
    Recipe { project: String },
    /// Forget a project. Its folder and local data stay
    Remove { project: String },
    /// Check this computer
    Doctor,
    /// Let coding agents do for a while what otherwise waits for you: risky work, and presses in environments connected
    /// to real services. Protected environments, remote databases and secret values stay off limits
    Bypass { /// on, off or status
        what: BypassDo, /// How long, such as 30m or 2h: 1 hour when left out, 24 hours at most
        #[arg(long = "for")] length: Option<String> },
    /// Answer a coding agent (MCP over standard input)
    Mcp,
    /// Let paired devices control this computer without the Forge window, on a server for example
    Serve { /// Show a code for a new device
        #[arg(long)] pair: bool, /// Also let devices in from the network this computer is on now
        #[arg(long)] home: bool },
    /// Windows: take over the projects of an older Forge inside WSL, and make `forge` there this one
    MoveFromWsl { distribution: String },
    /// Windows: make `forge` in a WSL terminal this one
    ConnectWsl { distribution: String },
    /// One request of the window's own kind, for scripts and tests
    #[command(hide = true)]
    Ask { op: String, #[arg(default_value = "{}")] args: String, #[arg(long)] computer: Option<String>, /// Stay, so an opened port stays open
        #[arg(long)] hold: bool },
    #[command(hide = true)]
    Keep { project: String },
}

#[derive(Subcommand)]
enum OrbitDo {
    /// Ask Orbit on this computer for a key; you allow it in Orbit
    Connect,
    /// Throw the key away
    Forget,
}

#[derive(Clone, Copy, clap::ValueEnum)]
enum BypassDo {
    On,
    Off,
    Status,
}

#[derive(Clone, Copy, clap::ValueEnum)]
enum Switch {
    On,
    Off,
}

#[derive(Subcommand)]
enum EnvDo {
    /// Create an environment with any name
    Add { project: String, env: String, /// Ask before starting it and never share it
        #[arg(long)] protected: bool },
    /// Variable names and settings
    Show { project: String, env: String },
    /// Save one value; it is asked for, or read from standard input
    Set { project: String, env: String, name: String, /// Only for this app
        #[arg(long)] app: Option<String> },
    Unset { project: String, env: String, name: String, #[arg(long)] app: Option<String> },
    /// Read a .env file ("-" for standard input). The environment is created when it is new. Values that differ from
    /// the saved ones are asked about
    Import { project: String, env: String, file: PathBuf, #[arg(long)] app: Option<String>, /// Replace every value that differs
        #[arg(long, conflicts_with = "keep")] replace: bool, /// Keep every saved value that differs
        #[arg(long)] keep: bool },
    /// Write the values as a .env file ("-" or nothing for standard output). Only a person gets them
    Export { project: String, env: String, file: Option<PathBuf>, /// What this app gets: the values for every app and its own
        #[arg(long)] app: Option<String>, /// Replace the file without asking
        #[arg(long)] force: bool },
    /// Move the project's .env files into the vault: their values into the environments, the files themselves sealed,
    /// so `forge env revert` puts them back as they were
    Vault { project: String, /// Only the files of this environment
        env: Option<String>, #[arg(long, conflicts_with = "keep")] replace: bool, #[arg(long)] keep: bool, /// Don't ask. Where the Forge app is installed, it asks all the same
        #[arg(long)] yes: bool },
    /// Put .env files that were moved into the vault back into the folder
    Revert { project: String, /// One of them, such as .env; all when left out
        file: Option<String>, /// Replace files that are there now
        #[arg(long)] force: bool, /// With the values Forge has now instead of the file as it was
        #[arg(long)] current: bool },
    /// Create environments from .env texts in AWS Secrets Manager, named <prefix>/<environment>/<app>
    ImportAws { project: String, #[arg(long)] prefix: String, #[arg(long)] profile: String, #[arg(long)] region: String },
    /// Names that one environment has and the other lacks
    Compare { project: String, first: String, second: String },
    Rename { project: String, env: String, to: String },
    Protect { project: String, env: String, #[arg(long)] off: bool },
    /// Use a real AWS account, through this computer's own sign-in
    Aws { project: String, env: String, profile: String, #[arg(long)] region: String },
    /// Say where a service runs: local or remote
    Service { project: String, env: String, service: String, place: String },
    /// Reach a private database through AWS Session Manager
    Tunnel { project: String, env: String, name: String, /// Port the apps use on localhost
        #[arg(long)] port: u16, #[arg(long)] target: String, #[arg(long)] host: String, #[arg(long)] remote_port: u16 },
    /// Copy tunnels, services and AWS settings (not variables) from another environment
    CopySettings { project: String, from: String, to: String },
    /// Delete an environment, its saved values and its local data
    Remove { project: String, env: String },
}

fn main() {
    let usual = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |why| {
        // `forge logs shop api | head`: whoever read this has enough. That is no fault of Forge.
        let left = if cfg!(windows) { "(os error 232)" } else { "(os error 32)" };
        if why.payload().downcast_ref::<String>().is_some_and(|w| w.starts_with("failed printing to stdout") && w.ends_with(left)) {
            // As other programs end then.
            std::process::exit(141);
        }
        usual(why);
    }));
    if let Err(error) = work(Cli::parse().command) {
        eprintln!("{error:#}");
        std::process::exit(1);
    }
}

fn say(text: &str) {
    eprintln!("  {text}");
}

fn work(command: Do) -> Result<()> {
    if let Do::Mcp = command {
        return mcp::serve();
    }
    let mut store = Store::open()?;
    let s = &mut store;
    match command {
        Do::Add { path, name, only } => {
            let (name, apps) = mcp::add_project(s, &mcp::given_path(&path.to_string_lossy()), name.as_deref(), &only, false)?;
            println!("{name}:");
            let p = s.project(&name)?;
            for app in &apps {
                let a = &p.apps[app];
                println!("  {app}: {} (port {}{})", a.run, a.port, if a.needs.is_empty() { String::new() } else { format!(", needs {}", a.needs.join(", ")) });
            }
            if p.envs.is_empty() {
                println!("Next: forge env add {name} <environment name>");
            }
        }
        Do::Import { what, into, name, only, no_variables, all } => {
            let path = if import::is_address(&what) { import::clone(s, &what, into.map(|i| mcp::given_path(&i.to_string_lossy())).as_deref(), &say)? } else { mcp::given_path(&what) };
            let found = import::look_in(s, &path)?;
            if found.is_empty() {
                bail!("no project with an app in {}. Describe it in a {} file.", path.display(), detect::RECIPE);
            }
            if found.len() > 1 && !all {
                for f in &found {
                    println!("{}{}  {}\n  apps: {}{}", f.name, f.known.as_ref().map_or(String::new(), |_| " (in Forge already)".into()), f.path.display(), list(f.apps.iter()), if f.env_files.is_empty() { String::new() } else { format!("\n  variables: {}", f.env_files.join(", ")) });
                }
                bail!("{} projects are in there. Import one of these folders, or all with --all.", found.len());
            }
            for f in found.iter().filter(|f| found.len() == 1 || f.known.is_none()) {
                let wish = import::Wish { name: name.as_deref().filter(|_| found.len() == 1), apps: &only, env_files: !no_variables };
                match import::import(s, &f.path, &wish, &say) {
                    Ok((name, _)) => println!("{name} is in Forge. Start it: forge start {name} local"),
                    Err(error) if found.len() > 1 => eprintln!("{}: {error:#}", f.name),
                    Err(error) => return Err(error),
                }
            }
        }
        Do::Clean { project, yes, also } => {
            let items = clean::look(s, project.as_deref(), &say)?;
            let (go, stay): (Vec<_>, Vec<_>) = items.into_iter().partition(|i| i.usual || also.contains(&i.name));
            let line = |i: &clean::Item| println!("  {:>8}  {}{}  ({})", clean::size(i.bytes), if i.project.is_empty() { String::new() } else { format!("{}: ", i.project) }, i.name, i.about);
            if !stay.is_empty() {
                println!("Stays, unless you name it with --also:");
                stay.iter().for_each(line);
            }
            if yes && project.is_none() && !approve::can_ask(s) {
                bail!("name the project: only a person cleans up all of them at once");
            }
            if go.is_empty() {
                println!("There is nothing to clean up.");
                return Ok(());
            }
            println!("Can go, {} together:", clean::size(go.iter().map(|i| i.bytes).sum()));
            go.iter().for_each(line);
            let sure = go.iter().any(|i| !i.usual);
            // What comes back by itself, of one project: an agent may do that too.
            if sure || !yes || project.is_none() {
                approve::person(s, |_| Ok(Some(ask::clean_up(project.as_deref(), &go, yes))))?;
            }
            let ids: Vec<String> = go.into_iter().map(|i| i.id).collect();
            let (freed, kept) = clean::clean(s, project.as_deref(), &ids, sure, &say)?;
            kept.iter().for_each(|k| println!("not deleted: {k}"));
            println!("{} freed", clean::size(freed));
        }
        Do::Init { project, env, yes } => {
            let env = env.map_or_else(|| run::current(s, &project).or_else(|_| mcp::default_env(s, &project)), Ok)?;
            let (confirmed, sure) = agreed(s, &project, &env, Begin::Init, &[], yes)?;
            show(&mcp::run_init(s, &project, &env, confirmed, sure, &say)?)?;
        }
        Do::Step { project, name, app, command, makes, from, heavy, risky, agent, remove } => {
            if remove {
                let yes = approve::person(s, |s| ask::remove_mine(s, &project, "set-up step", &name))?;
                mcp::remove_step(s, &project, &name, yes.is_none())?;
                println!("removed");
                return Ok(());
            }
            let mut step = Step { name, app: app.unwrap_or_default(), command: command.unwrap_or_default(), makes, from, agent: agent || !at_terminal(), heavy, risky };
            step.check(&s.project(&project)?.apps)?;
            if !step.agent {
                step.agent = approve::person(s, |s| ask::save_step(s, &project, &step)).map_err(ask::or_as_agent)?.is_none();
            }
            let old = s.project(&project)?.init.iter().find(|x| x.name == step.name).map(|x| x.name.clone());
            mcp::set_step(s, &project, step, old.as_deref())?;
            println!("saved. It runs before the next start.");
        }
        Do::List => {
            for (name, p) in &s.state.projects {
                println!("{name}  {}", p.root.display());
                println!("  apps: {}", list(p.apps.keys()));
                println!("  environments: {}", p.envs.iter().map(|(n, e)| if e.protected { format!("{n} (protected)") } else { n.clone() }).collect::<Vec<_>>().join(", "));
            }
        }
        Do::Start { project, env, only, yes, limited } => {
            share::close_expired(s)?;
            let env = env.map_or_else(|| mcp::default_env(s, &project), Ok)?;
            let (confirmed, sure) = agreed(s, &project, &env, Begin::Start, &only, yes)?;
            show(&run::start(s, &project, &env, &Options { only, confirmed, sure, limited, ..Default::default() }, &say)?)?;
        }
        Do::Buttons { project } => {
            let p = s.project(&project)?;
            for (name, b) in &p.buttons {
                let what = match (&b.app, &b.command) {
                    (Some(app), Some(command)) => format!("runs \"{command}\" in {app}"),
                    _ => format!("starts {}{}", b.start.join(", "), b.commands.iter().map(|(a, c)| format!(", {a} with \"{c}\"")).collect::<String>()),
                };
                let marks: String = [(b.heavy, ", heavy"), (run::risky_button(p, b), ", risky: asks every time")].iter().filter(|(on, _)| *on).map(|(_, m)| *m).collect();
                println!("{name}: {what}{marks}{}", if b.about.is_empty() { String::new() } else { format!(" ({})", b.about) });
            }
            for (name, app) in &p.apps {
                println!("{name}: usually \"{}\", scripts: {}", app.run, list(detect::scripts(&p.root, app).iter().map(|s| &s.name)));
            }
        }
        Do::Button { project, name, start, with, app, command, about, heavy, risky, agent, remove } => {
            if remove {
                let yes = approve::person(s, |s| ask::remove_mine(s, &project, "button", &name))?;
                mcp::remove_button(s, &project, &name, yes.is_none())?;
                println!("removed");
                return Ok(());
            }
            let commands = with.iter().map(|w| w.split_once('=').map(|(a, c)| (a.to_string(), c.to_string())).with_context(|| format!("--with {w}: write app=command"))).collect::<Result<_>>()?;
            let mut button = Button { about, start, commands, app, command, agent: agent || !at_terminal(), heavy, risky };
            button.check(name.trim(), &s.project(&project)?.apps)?;
            if !button.agent {
                let yes = approve::person(s, |s| ask::save_button(s, &project, name.trim(), &button)).map_err(ask::or_as_agent)?;
                // One that only starts apps is the same for everybody, so nobody was asked whether its words are true.
                button.risky |= yes.is_none() && mcp::looks_risky(s.project(&project)?, &button);
            }
            mcp::set_button(s, &project, &name, button, None)?;
            println!("saved");
        }
        Do::Press { project, button, env, yes, limited } => {
            share::close_expired(s)?;
            let env = env.map_or_else(|| run::current(s, &project).or_else(|_| mcp::default_env(s, &project)), Ok)?;
            let agreed = approve::person(s, |s| ask::press(s, &project, &env, &button, yes))?;
            let yes = agreed.is_some();
            // Bypass mode asks nobody. A terminal gives less there: an agent's button keeps running without the secrets.
            let bypassed = !yes && at_terminal() && bypass::is_on(s);
            if bypassed && ask::press_matters(s, &project, &env, &button, false)?.is_some() {
                bypass::record(s, &project, format!("at a terminal, in bypass mode: pressed \"{button}\" in {env}"));
            }
            let (confirmed, sure) = agreed.map_or((false, bypassed), |q| (q.typed.is_some(), q.risky));
            let asked = mcp::Asked { by_agent: !yes && !bypassed, confirmed, sure, limited };
            match mcp::press(s, &project, &env, &button, asked, &say)? {
                serde_json::Value::String(_) => println!("done"),
                _ => show(&run::status(s, &project)?)?,
            }
        }
        Do::Restart { project, yes } => {
            let env = run::current(s, &project).or_else(|_| mcp::default_env(s, &project))?;
            let (confirmed, sure) = agreed(s, &project, &env, Begin::Restart, &[], yes)?;
            show(&run::start(s, &project, &env, &Options { confirmed, restart: true, sure, ..Default::default() }, &say)?)?;
        }
        Do::Stop { project } => {
            run::stop(s, &project)?;
            println!("{project} stopped");
        }
        Do::Status { project } => {
            share::close_expired(s)?;
            let names: Vec<String> = match project {
                Some(p) => vec![p],
                None => s.dockers().iter().filter_map(|d| d.containers(None).ok()).flatten().filter(|c| c.role == "pod" && c.running).map(|c| c.project).filter(|p| s.state.projects.contains_key(p)).collect(),
            };
            if names.is_empty() {
                println!("nothing is running");
            }
            for name in names {
                let shown = show(&run::status(s, &name)?);
                // docker stats takes a moment, so only what runs is asked.
                for u in run::usage(s, &name).unwrap_or_default() {
                    println!("  {} ({}): {:.0}% CPU, {}{}", u.part, u.role, u.cpu, u.memory, u.limited.map_or(String::new(), |l| format!(", limited: {l}")));
                }
                shown?;
            }
        }
        Do::Shell { project, app, env, secrets, heavy, limited } => {
            // Docker needs one for this. Who sits there is asked below.
            if !at_terminal() {
                bail!("a shell needs a person at a terminal. Agents run one command with the run tool, or with a button");
            }
            let env = env.map_or_else(|| run::current(s, &project).or_else(|_| mcp::default_env(s, &project)), Ok)?;
            let asked = approve::person(s, |s| ask::shell(s, &project, &app, &env, secrets))?;
            if asked.is_none() && run::current(s, &project).is_ok_and(|c| c == env) {
                ask::unasked(s, &project, &env, &format!("opened a shell in {app}"))?;
            }
            let confirmed = asked.is_some_and(|q| q.typed.is_some());
            let code = run::shell(s, &project, &env, &run::Shell { app: &app, secrets, confirmed, heavy, limited }, &say)?;
            std::process::exit(code);
        }
        Do::Limits { project, cpus, memory, power_saver, gaming, usual } => {
            let on = |x: Switch| matches!(x, Switch::On);
            if let Some(project) = project.as_deref().filter(|_| usual || cpus.is_some() || memory.is_some()) {
                let usual_caps = power::caps(s, project);
                let caps = (!usual).then(|| forge::model::Caps { cpus: cpus.unwrap_or(usual_caps.cpus), memory: memory.clone().unwrap_or(usual_caps.memory) });
                if let Some(c) = &caps {
                    c.check()?;
                }
                s.change(|st, _| { st.projects.get_mut(project).with_context(|| format!("no project \"{project}\""))?.limits = caps; Ok(()) })?;
            } else if cpus.is_some() || memory.is_some() || power_saver.is_some() || gaming.is_some() {
                let mut l = s.state.settings.limits.clone();
                l.cpus = cpus.unwrap_or(l.cpus);
                l.memory = memory.unwrap_or(l.memory);
                l.power_saver = power_saver.map_or(l.power_saver, on);
                l.gaming = gaming.map_or(l.gaming, on);
                forge::model::Caps { cpus: l.cpus, memory: l.memory.clone() }.check()?;
                s.change(|st, _| { st.settings.limits = l; Ok(()) })?;
            }
            let l = &s.state.settings.limits;
            let caps = project.as_deref().map_or(forge::model::Caps { cpus: l.cpus, memory: l.memory.clone() }, |p| power::caps(s, p));
            println!("Heavy work gets {} CPUs and {}{}", caps.cpus, caps.memory, project.as_deref().map_or(String::new(), |p| format!(" in {p}")));
            println!("  on power saver: {}", if l.power_saver { "yes" } else { "no" });
            println!("  while gaming: {}", if l.gaming { "yes" } else { "no" });
            println!("Power saver is {}", if power::power_saver() { "on" } else { "off" });
            println!("Gaming: {}", match (s.state.orbit.is_some(), power::orbit_gaming(s)) {
                (false, _) => "not known. Let Orbit tell: forge orbit connect".to_string(),
                (true, None) => "not known: Orbit is not running, or doesn't say".to_string(),
                (true, Some(g)) => if g { "yes".into() } else { "no".into() },
            });
        }
        Do::Orbit(OrbitDo::Connect) => {
            power::orbit_connect(s, &say)?;
            println!("connected to Orbit");
        }
        Do::Orbit(OrbitDo::Forget) => {
            power::orbit_forget(s)?;
            println!("forgotten");
        }
        Do::Logs { project, part, lines, errors } => println!("{}", run::logs(s, &project, &part, lines, errors)?.trim_end()),
        Do::Env(command) => env(s, command)?,
        Do::Seed { project, env, app, command, agent } => {
            let running = run::current(s, &project)?;
            if running != env {
                bail!("{project} is running {running}, not {env}. Start {env} first.");
            }
            let mine = !agent && at_terminal();
            let new = app.as_deref().zip(command.as_deref());
            let asked = approve::person(s, |s| ask::seed(s, &project, &env, new.map(|(a, c)| (a, c, mine))));
            let yes = if mine && new.is_some() { asked.map_err(ask::or_as_agent) } else { asked }?.is_some();
            if let Some((app, command)) = new {
                mcp::save_seed(s, &project, &env, app, command, !(mine && yes))?;
            }
            let confirmed = yes && s.env(&project, &env)?.protected;
            let bypassed = !yes && at_terminal() && bypass::is_on(s);
            if let Some(seed) = s.env(&project, &env)?.seed.clone().filter(|_| bypassed) {
                ask::unasked(s, &project, &env, &format!("ran the seed \"{}\"", seed.command))?;
            }
            println!("{}", run::seed(s, &project, confirmed, !yes && !bypassed)?);
        }
        Do::Save { project, env, name } => println!("saved {} service(s). Start again when you like.", run::save(s, &project, &env, &name)?),
        Do::Restore { project, env, name } => {
            approve::person(s, |s| ask::restore(s, &project, &env, &name).map(Some))?;
            println!("restored {} service(s). Start again when you like.", run::restore(s, &project, &env, &name)?);
        }
        Do::Share { project, app, public, with, minutes } => {
            share::close_expired(s)?;
            let links = if public { share::public(s, &project, &app, &with, minutes, &say)? } else { share::tailnet(s, &project, &app, &with, &say)? };
            for (app, link) in links {
                println!("{app}: {link}");
            }
            if public {
                println!("Send the link and the passcode. Whoever has both can open it for {minutes} minutes.");
            }
        }
        Do::Unshare { project } => {
            share::close(s, &project)?;
            println!("closed");
        }
        Do::Login { project, env } => {
            api::login(s, &project, &env, &say)?;
            println!("signed in");
        }
        Do::Recipe { project } => {
            let p = s.project(&project)?;
            let path = p.root.join(detect::RECIPE);
            if path.exists() {
                bail!("{} already exists", path.display());
            }
            std::fs::write(&path, detect::recipe_text(&p.apps, &p.buttons, &p.init)?)?;
            println!("wrote {}", path.display());
        }
        Do::Remove { project } => {
            approve::person(s, |s| ask::remove(s, &project).map(Some))?;
            run::stop(s, &project)?;
            s.change(|state, _| Ok(state.remove_project(&project)))?;
            println!("removed");
        }
        Do::Bypass { what, length } => {
            match what {
                BypassDo::On => {
                    let minutes = length.as_deref().map_or(Ok(bypass::USUAL_MINUTES), bypass::minutes)?;
                    bypass::check(minutes)?;
                    approve::person(s, |_| Ok(Some(ask::bypass_on(minutes))))?;
                    bypass::set(s, Some(minutes), "the command line")?;
                }
                // It only takes rights away, so anybody may.
                BypassDo::Off => {
                    bypass::set(s, None, "the command line")?;
                }
                BypassDo::Status => {}
            }
            match bypass::until(s, bypass::now()) {
                Some(until) => println!("bypass mode is on for {} more. What agents do is listed in the window's activity.", bypass::length(until.saturating_sub(bypass::now()).div_ceil(60))),
                None => println!("bypass mode is off"),
            }
        }
        Do::Doctor => doctor(s),
        Do::Serve { pair, home } => {
            approve::person(s, |s| Ok(ask::serve(s, pair, home)))?;
            if home {
                api::from_window(None, "home", &serde_json::json!({"on": true}))?;
            }
            api::from_window(None, "device_access", &serde_json::json!({"on": true}))?;
            *s = Store::open()?;
            let unknown = s.state.devices.iter().filter(|(key, _)| !link::is_paired(s, key)).map(|(_, d)| approve::shown(&d.name)).collect::<Vec<_>>();
            if !unknown.is_empty() {
                eprintln!("not let in, because this Forge has no proof that it paired them: {}. Pair them again", unknown.join(", "));
            }
            approve::serve(s)?;
            if pair {
                println!("{}", link::offer(&mut Store::open()?)?);
            }
            link::open_again(&Store::open()?);
            link::follow();
            eprintln!("paired devices can connect on port {}. Ctrl+C ends it.", link::port());
            loop {
                std::thread::park();
            }
        }
        Do::Ask { op, args, computer, hold } => {
            let mut answer = ask::request(s, computer.as_deref(), &op, &args)?;
            // Follow a longer request to its end.
            while let Some(id) = answer["job"].as_u64() {
                std::thread::sleep(std::time::Duration::from_millis(300));
                let now = api::from_window(computer.as_deref(), "job", &serde_json::json!({"id": id}))?;
                if let Some(error) = now["error"].as_str() {
                    bail!("{error}");
                }
                if let Some(result) = now.get("result") {
                    answer = result.clone();
                }
            }
            println!("{answer}");
            if hold {
                loop {
                    std::thread::park();
                }
            }
        }
        Do::MoveFromWsl { distribution } => {
            approve::person(s, |_| Ok(Some(ask::move_from_wsl(&distribution))))?;
            println!("moved {}", list(moving::from_distribution(s, &distribution)?.iter()));
            moving::connect_terminal(&distribution)?;
            println!("\"forge\" in {distribution} is this Forge now");
        }
        Do::ConnectWsl { distribution } => {
            moving::connect_terminal(&distribution)?;
            println!("\"forge\" in {distribution} is this Forge now");
        }
        Do::Keep { project } => keep::keep(&project)?,
        Do::Mcp => {}
    }
    Ok(())
}

fn env(s: &mut Store, command: EnvDo) -> Result<()> {
    match command {
        EnvDo::Add { project, env, protected } => {
            mcp::add_env(s, &project, &env)?;
            s.change(|state, _| { state.env_mut(&project, &env)?.protected = protected; Ok(()) })?;
            println!("created {env}. Without variables, everything it needs runs locally.");
        }
        EnvDo::Show { project, env } => {
            let (p, e) = (s.project(&project)?, s.env(&project, &env)?);
            println!("{env}{}", if e.protected { " (protected)" } else { "" });
            if let Some(profile) = &e.aws_profile {
                println!("  AWS: {profile}, {}", e.aws_region.as_deref().unwrap_or("us-east-1"));
            }
            for (name, t) in &e.tunnels {
                println!("  tunnel {name}: localhost:{} to {}:{}", t.port, t.host, t.remote_port);
            }
            for key in p.apps.values().flat_map(|a| a.needs.clone()).collect::<BTreeSet<_>>() {
                let remote = p.apps.iter().filter(|(_, a)| a.needs.contains(&key)).any(|(n, a)| e.values(&s.vault, n).is_ok_and(|v| run::place(e, &key, &v, &a.needs) == Place::Remote));
                println!("  {key}: {}", if remote { "remote" } else { "local" });
            }
            for app in p.apps.keys() {
                println!("  {app}: {}", e.names(app).join(" "));
            }
        }
        EnvDo::Set { project, env, name, app } => {
            check_variable(&name)?;
            check_app(s, &project, app.as_deref())?;
            s.env(&project, &env)?;
            loses(s, &project, &env, app.as_deref(), vec![name.clone()], false)?;
            let value = if at_terminal() { rpassword::prompt_password(format!("{name}: "))? } else { read_stdin()?.trim_end_matches(['\r', '\n']).to_string() };
            s.change(|state, vault| state.env_mut(&project, &env)?.set(vault, app.as_deref().unwrap_or(ALL_APPS), &name, &value))?;
            println!("saved {name}. Restart to use it.");
        }
        EnvDo::Unset { project, env, name, app } => {
            loses(s, &project, &env, app.as_deref(), vec![name.clone()], true)?;
            let gone = s.change(|state, _| Ok(state.env_mut(&project, &env)?.vars.get_mut(app.as_deref().unwrap_or(ALL_APPS)).and_then(|v| v.remove(&name)).is_some()))?;
            if !gone {
                bail!("{env} has no {name} there");
            }
            println!("removed {name}");
        }
        EnvDo::Import { project, env, file, app, replace, keep } => {
            check_app(s, &project, app.as_deref())?;
            let app = app.as_deref().unwrap_or(ALL_APPS);
            let text = if file.as_os_str() == "-" { read_stdin()? } else { std::fs::read_to_string(mcp::given_path(&file.to_string_lossy())).with_context(|| file.display().to_string())? };
            let look = dotenv::import_look(s, &project, &env, app, &text, true)?;
            let labels: Vec<(String, String)> = look.conflicts.iter().map(|n| (n.clone(), n.clone())).collect();
            let replace = which(&labels, &dotenv::already(s, &project, &env, true), replace, keep, file.as_os_str() == "-")?;
            loses(s, &project, &env, Some(app), look.conflicts.into_iter().filter(|n| replace.takes(n)).collect(), false)?;
            if !s.project(&project)?.envs.contains_key(&env) {
                mcp::add_env(s, &project, &env)?;
            }
            println!("{env}: {}", dotenv::import(s, &project, &env, app, &text, &replace, true)?);
        }
        EnvDo::Export { project, env, file, app, force } => {
            check_app(s, &project, app.as_deref())?;
            s.env(&project, &env)?;
            let path = file.filter(|f| f.as_os_str() != "-").map(|f| std::path::absolute(mcp::given_path(&f.to_string_lossy()))).transpose()?;
            if let Some(folder) = path.as_ref().filter(|p| p.is_dir()) {
                bail!("{} is a folder", folder.display());
            }
            approve::person(s, |s| ask::export(s, &project, &env, app.as_deref(), path.as_deref(), force).map(Some)).map_err(|e| anyhow::anyhow!("{e:#}. Values go to a person only; agents get variable names, also in bypass mode"))?;
            let (text, count) = dotenv::export(s, &project, &env, app.as_deref().unwrap_or(ALL_APPS))?;
            match path {
                None => print!("{text}"),
                Some(path) => {
                    let private = dotenv::write(&path, &text)?;
                    eprintln!("wrote {count} values to {}{}", path.display(), if private { ", readable by you only" } else { dotenv::readable(private) });
                }
            }
        }
        EnvDo::Vault { project, env, replace, keep, yes } => {
            let look = dotenv::vault_look(s, &project, env.as_deref(), true)?;
            if look.files.is_empty() {
                bail!("there is no .env file in {}", s.project(&project)?.root.display());
            }
            dotenv::tracked_refusal(&look.tracked)?;
            for f in &look.files {
                let apps = if f.apps == [ALL_APPS] { "every app".to_string() } else { f.apps.join(", ") };
                println!("  {} goes to {}{}, {apps}{}", f.path, f.env, if f.new_env { " (new)" } else { "" }, if f.before { ", in place of the one moved before, which is then gone" } else { "" });
            }
            let labels: Vec<(String, String)> = look.conflicts.iter().map(|c| (c.id.clone(), c.words())).collect();
            // Which of the values in a protected environment are the same isn't said here.
            let guarded = look.conflicts.iter().any(|c| s.env(&project, &c.env).is_ok_and(|e| e.protected));
            let replace = which(&labels, if guarded { "a value in Forge" } else { "another value in Forge" }, replace, keep, false)?;
            // --yes can be an agent's, so it doesn't stand for the typed name of a protected environment.
            let all = approve::asks_app(s) || !yes;
            approve::person(s, |s| Ok(ask::vault(s, &project, env.as_deref(), &replace)?.filter(|q| all || q.typed.is_some())))?;
            for line in dotenv::vault(s, &project, env.as_deref(), &replace, true)? {
                println!("{line}");
            }
        }
        EnvDo::Revert { project, file, force, current } => {
            let files: Vec<String> = file.into_iter().collect();
            approve::person(s, |s| ask::revert(s, &project, &files, current, force).map(Some))?;
            for line in dotenv::revert(s, &project, &files, true, current)? {
                println!("{line}");
            }
        }
        EnvDo::ImportAws { project, prefix, profile, region } => {
            let apps: Vec<String> = s.project(&project)?.apps.keys().cloned().collect();
            let mut envs = BTreeSet::new();
            let mut all = Vec::new();
            for saved in aws::saved_envs(&s.docker(&project)?, &prefix, &profile, &region)? {
                match app_for(&apps, &saved.app) {
                    Some(app) => all.push((app, saved)),
                    None => println!("{}: no app matches \"{}\", skipped", saved.env, saved.app),
                }
            }
            let lost: Vec<ask::Lost> = all.iter().map(|(app, saved)| ask::Lost { env: saved.env.clone(), app: app.to_string(), names: envfile::parse(&saved.text).into_keys().collect() }).collect();
            approve::person(s, |s| ask::lose_values(s, &project, &lost, false))?;
            for (app, saved) in all {
                if !s.project(&project)?.envs.contains_key(&saved.env) {
                    mcp::add_env(s, &project, &saved.env)?;
                    // Looks like production: safe until its owner says otherwise.
                    let protect = saved.env.split('-').any(|w| w == "prod" || w == "production");
                    s.change(|state, _| { let e = state.env_mut(&project, &saved.env)?; e.protected = protect; Ok(()) })?;
                }
                println!("{} / {app}: {}", saved.env, dotenv::import(s, &project, &saved.env, app, &saved.text, &dotenv::Replace::All, true)?);
                envs.insert(saved.env);
            }
            println!("{} environment(s)", envs.len());
        }
        EnvDo::Compare { project, first, second } => {
            let (a, b) = (s.env(&project, &first)?, s.env(&project, &second)?);
            let mut same = true;
            for app in s.project(&project)?.apps.keys() {
                let (x, y): (BTreeSet<_>, BTreeSet<_>) = (a.names(app).into_iter().collect(), b.names(app).into_iter().collect());
                for (only, names) in [(&first, x.difference(&y)), (&second, y.difference(&x))] {
                    let names: Vec<_> = names.cloned().collect();
                    if !names.is_empty() {
                        same = false;
                        println!("{app}, only in {only}: {}", names.join(" "));
                    }
                }
            }
            if same {
                println!("both have the same variable names");
            }
        }
        EnvDo::Rename { project, env, to } => {
            approve::person(s, |s| ask::rename_env(s, &project, &env, &to))?;
            api::rename_env(s, &project, &env, &to)?;
            println!("{env} is now {to}");
        }
        EnvDo::Protect { project, env, off } => {
            if off {
                approve::person(s, |s| ask::unprotect(s, &project, &env).map(Some))?;
            }
            api::protect(s, &project, &env, !off)?;
            println!("{env} is {}", if off { "no longer protected" } else { "protected" });
        }
        EnvDo::Aws { project, env, profile, region } => {
            s.change(|state, _| { let e = state.env_mut(&project, &env)?; (e.aws_profile, e.aws_region) = (Some(profile.clone()), Some(region.clone())); Ok(()) })?;
            println!("{env} uses AWS profile {profile}");
        }
        EnvDo::Service { project, env, service, place } => {
            services::get(&service).with_context(|| format!("unknown service. Known: {}", services::ALL.iter().map(|s| s.key).collect::<Vec<_>>().join(", ")))?;
            let place = match place.as_str() { "local" => Place::Local, "remote" => Place::Remote, _ => bail!("say local or remote") };
            s.change(|state, _| { state.env_mut(&project, &env)?.services.insert(service.clone(), place); Ok(()) })?;
            println!("saved. Restart to use it.");
        }
        EnvDo::Tunnel { project, env, name, port, target, host, remote_port } => {
            check_name("tunnel", &name)?;
            let tunnel = Tunnel { port, target, host, remote_port };
            aws::tunnel_command(&tunnel)?;
            if s.env(&project, &env)?.aws_profile.is_none() {
                bail!("give {env} an AWS account first: forge env aws {project} {env} <profile> --region <region>");
            }
            s.change(|state, _| { state.env_mut(&project, &env)?.tunnels.insert(name.clone(), tunnel); Ok(()) })?;
            println!("saved tunnel {name}");
        }
        EnvDo::CopySettings { project, from, to } => {
            let source = s.env(&project, &from)?.clone();
            s.change(|state, _| {
                let e = state.env_mut(&project, &to)?;
                (e.aws_profile, e.aws_region, e.services, e.tunnels) = (source.aws_profile, source.aws_region, source.services, source.tunnels);
                Ok(())
            })?;
            println!("copied");
        }
        EnvDo::Remove { project, env } => {
            approve::person(s, |s| ask::remove_env(s, &project, &env).map(Some))?;
            api::remove_env(s, &project, &env)?;
            println!("removed {env}");
        }
    }
    Ok(())
}

/// Asks before saved values of a protected environment are replaced or deleted.
fn loses(s: &mut Store, project: &str, env: &str, app: Option<&str>, names: Vec<String>, deleted: bool) -> Result<()> {
    let lost = [ask::Lost { env: env.into(), app: app.unwrap_or(ALL_APPS).into(), names }];
    approve::person(s, |s| ask::lose_values(s, project, &lost, deleted)).map(drop)
}

/// The app a saved text belongs to: its exact name, or the only one that ends with it (`acme-api` for `api`).
fn app_for<'a>(apps: &'a [String], wanted: &str) -> Option<&'a String> {
    let ending: Vec<&String> = apps.iter().filter(|a| a.ends_with(&format!("-{wanted}"))).collect();
    apps.iter().find(|a| *a == wanted).or(if ending.len() == 1 { Some(ending[0]) } else { None })
}

fn check_app(s: &Store, project: &str, app: Option<&str>) -> Result<()> {
    let p = s.project(project)?;
    match app {
        Some(a) if !p.apps.contains_key(a) => bail!("{project} has no app \"{a}\". Known: {}", list(p.apps.keys())),
        _ => Ok(()),
    }
}

fn read_stdin() -> Result<String> {
    let mut text = String::new();
    std::io::stdin().read_to_string(&mut text)?;
    Ok(text)
}

/// Which values that differ from the saved ones to replace: as the flags say, or asked one by one. `labels`: the id of
/// each and how it is shown. `what` they have: see `dotenv::already`.
fn which(labels: &[(String, String)], what: &str, replace: bool, keep: bool, reading_stdin: bool) -> Result<dotenv::Replace> {
    if labels.is_empty() || keep {
        return Ok(dotenv::Replace::None);
    }
    if replace {
        return Ok(dotenv::Replace::All);
    }
    let names: Vec<String> = labels.iter().map(|(_, l)| l.clone()).collect();
    if reading_stdin || !at_terminal() {
        bail!("these have {what} already: {}. Say --replace or --keep", names.join(", "));
    }
    eprintln!("{} {} {what} already.", labels.len(), if labels.len() == 1 { "has" } else { "have" });
    let mut chosen = BTreeSet::new();
    let mut all: Option<bool> = None;
    for (id, label) in labels {
        let take = match all {
            Some(all) => all,
            None => loop {
                eprint!("  {label}: r replace, k keep, R replace all, K keep all? ");
                std::io::stderr().flush()?;
                let mut line = String::new();
                if std::io::stdin().read_line(&mut line)? == 0 {
                    bail!("nothing was changed");
                }
                match line.trim() {
                    "r" => break true,
                    "k" => break false,
                    "R" => { all = Some(true); break true }
                    "K" => { all = Some(false); break false }
                    _ => {}
                }
            },
        };
        if take {
            chosen.insert(id.clone());
        }
    }
    Ok(dotenv::Replace::Only(chosen))
}

/// Somebody can type here. It says how to ask for a value or whose a new button is meant to be, and never who that is:
/// an agent can make a terminal. A person is asked with `approve`.
fn at_terminal() -> bool {
    std::io::stdin().is_terminal()
}

/// Asks what a start needs a person for. Answers whether they agreed to the protected environment, and to the risky
/// set-up steps. In bypass mode those run without a question.
fn agreed(s: &mut Store, project: &str, env: &str, how: Begin, only: &[String], yes: bool) -> Result<(bool, bool)> {
    let asked = approve::person(s, |s| ask::begin(s, project, env, how, only, yes))?;
    Ok(asked.map_or((false, false), |q| (q.typed.is_some(), q.risky)))
}

fn show(status: &Status) -> Result<()> {
    println!("{}: {}", status.project, status.environment);
    let mut failed = false;
    for a in &status.apps {
        println!("  {}: {}{}", a.app, a.state, a.address.as_ref().map_or(String::new(), |x| format!("  {x}")));
        if let Some(problem) = &a.problem {
            failed = true;
            println!("    {}", problem.replace('\n', "\n    "));
        }
    }
    for line in status.services.iter().chain(&status.shared) {
        println!("  {line}");
    }
    for note in &status.notes {
        println!("  note: {note}");
    }
    if failed {
        bail!("not everything is running");
    }
    Ok(())
}

fn doctor(s: &Store) {
    let version = |program: &str, args: &[&str]| std::process::Command::new(program).args(args).output().ok().filter(|o| o.status.success()).map(|o| String::from_utf8_lossy(&o.stdout).lines().next().unwrap_or_default().to_string());
    let places = std::iter::once(docker::Docker::Here).chain(docker::distributions().into_iter().map(docker::Docker::Wsl));
    for d in places {
        match d.run(&["version", "--format", "{{.Server.Version}}"]) {
            Ok(v) => {
                println!("Docker ({}): {v}", d.name());
                // Before 28, others on the same network could reach ports that were meant for this computer only.
                if cfg!(target_os = "linux") && v.split('.').next().and_then(|n| n.parse::<u32>().ok()).is_some_and(|n| n < 28) {
                    println!("  Update Docker to 28 or newer: in older ones, others on your network can reach the apps that run here");
                }
            }
            Err(e) => println!("Docker ({}): {e:#}", d.name()),
        }
    }
    println!("Vault key: {}{}", s.vault.key_place, if s.vault.key_place.contains("file") { ". Anyone who can read your files can read it" } else { "" });
    match approve::why_app(s) {
        Some(why) => {
            println!("Questions for a person: answered in the Forge window or on a paired device, never at a terminal. That is because {why}");
            if !approve::has_screen() {
                println!("  There is no screen here for that window. Devices that are paired already can answer while `forge serve` runs");
                if s.state.settings.app.is_empty() {
                    println!("  Is this a server? Then use the command alone, and the terminal asks: sudo install {} /usr/local/bin/forge", std::env::current_exe().map_or("forge".into(), |p| p.display().to_string()));
                } else {
                    println!("  Is this a server now? The README says what to do then, at \"A server without a screen\"");
                }
            }
        }
        None => println!("Questions for a person: asked at the terminal, because the Forge app was never here. A program can pretend to be a terminal, so don't let agents work on this computer unwatched"),
    }
    println!("AWS (only for real AWS environments): {}", version("aws", &["--version"]).unwrap_or("not installed".into()));
    println!("Tailscale (only for sharing): {}", if share::tailscale().is_ok() { "running" } else { "not running here" });
}

#[cfg(test)]
mod tests {
    use super::app_for;

    #[test]
    fn saved_texts_go_to_the_exact_app() {
        let apps = ["admin-api", "api", "shop-web"].map(String::from);
        assert_eq!(app_for(&apps, "api").unwrap(), "api");
        assert_eq!(app_for(&apps, "web").unwrap(), "shop-web");
        assert!(app_for(&["a-api".into(), "b-api".into()], "api").is_none());
    }
}
