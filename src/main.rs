use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use forge::model::{ALL_APPS, Button, Place, Step, Store, Tunnel, check_name, check_variable, list};
use forge::run::{self, Options, Status};
use forge::{api, aws, clean, detect, docker, import, keep, link, mcp, moving, services, share};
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
    Clean { project: Option<String>, /// Don't ask
        #[arg(long)] yes: bool, /// Something more to delete, by its name in the list
        #[arg(long)] also: Vec<String> },
    /// Do all set-up steps of a project again and start it
    Init { project: String, env: Option<String> },
    /// Add or change a set-up step: what a fresh clone needs before its apps can start
    Step { project: String, name: String, #[arg(long, required_unless_present = "remove")] app: Option<String>, #[arg(long, required_unless_present = "remove")] command: Option<String>, /// Files and folders it makes, comma separated
        #[arg(long, value_delimiter = ',')] makes: Vec<String>, /// Files it reads: it runs again when they change
        #[arg(long, value_delimiter = ',')] from: Vec<String>, #[arg(long)] remove: bool },
    /// Projects and their environments
    List,
    /// Start a project, or switch it to another environment
    Start { project: String, env: Option<String>, #[arg(long, value_delimiter = ',')] only: Vec<String> },
    /// Start again with the newest settings
    Restart { project: String },
    /// Stop a project; its local data stays
    Stop { project: String },
    Status { project: Option<String> },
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
        #[arg(long, requires = "command", conflicts_with = "start")] app: Option<String>, #[arg(long, requires = "app")] command: Option<String>, #[arg(long, default_value = "")] about: String, #[arg(long)] remove: bool },
    /// Do what a button does
    Press { project: String, button: String, env: Option<String> },
    /// Fill the local database; the command is saved and replayed next time
    Seed { project: String, env: String, #[arg(long, requires = "command")] app: Option<String>, #[arg(long, requires = "app")] command: Option<String> },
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
    /// Read a .env file ("-" for standard input). The environment is created when it is new
    Import { project: String, env: String, file: PathBuf, #[arg(long)] app: Option<String> },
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
            let (name, apps) = mcp::add_project(s, &mcp::given_path(&path.to_string_lossy()), name.as_deref(), &only)?;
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
            if yes && project.is_none() && !std::io::stdin().is_terminal() {
                bail!("name the project: only a person cleans up all of them at once");
            }
            if go.is_empty() {
                println!("There is nothing to clean up.");
                return Ok(());
            }
            println!("Can go, {} together:", clean::size(go.iter().map(|i| i.bytes).sum()));
            go.iter().for_each(line);
            let sure = go.iter().any(|i| !i.usual);
            if sure {
                confirm("Some of it can't be made again. Type delete to go on: ", "delete")?;
            } else if !yes {
                confirm("Packages and builds come back at the next start. Type yes to delete them: ", "yes")?;
            }
            let ids: Vec<String> = go.into_iter().map(|i| i.id).collect();
            let (freed, kept) = clean::clean(s, project.as_deref(), &ids, sure, &say)?;
            kept.iter().for_each(|k| println!("not deleted: {k}"));
            println!("{} freed", clean::size(freed));
        }
        Do::Init { project, env } => {
            let env = env.map_or_else(|| run::current(s, &project).or_else(|_| mcp::default_env(s, &project)), Ok)?;
            let confirmed = confirm_protected(s, &project, &env, "do this there")?;
            show(&mcp::run_init(s, &project, &env, confirmed, &say)?)?;
        }
        Do::Step { project, name, app, command, makes, from, remove } => {
            let agent = !std::io::stdin().is_terminal();
            if remove {
                mcp::remove_step(s, &project, &name, agent)?;
                println!("removed");
                return Ok(());
            }
            let old = s.project(&project)?.init.iter().find(|x| x.name == name).cloned();
            if agent && old.as_ref().is_some_and(|x| !x.agent) {
                bail!("the user made \"{name}\". Choose another name.");
            }
            let step = Step { name: name.clone(), app: app.unwrap_or_default(), command: command.unwrap_or_default(), makes, from, agent };
            mcp::set_step(s, &project, step, old.map(|x| x.name).as_deref())?;
            println!("saved. It runs before the next start.");
        }
        Do::List => {
            for (name, p) in &s.state.projects {
                println!("{name}  {}", p.root.display());
                println!("  apps: {}", list(p.apps.keys()));
                println!("  environments: {}", p.envs.iter().map(|(n, e)| if e.protected { format!("{n} (protected)") } else { n.clone() }).collect::<Vec<_>>().join(", "));
            }
        }
        Do::Start { project, env, only } => {
            share::close_expired(s)?;
            let env = env.map_or_else(|| mcp::default_env(s, &project), Ok)?;
            let confirmed = confirm_protected(s, &project, &env, "start it")?;
            show(&run::start(s, &project, &env, &Options { only, confirmed, ..Default::default() }, &say)?)?;
        }
        Do::Buttons { project } => {
            let p = s.project(&project)?;
            for (name, b) in &p.buttons {
                let what = match (&b.app, &b.command) {
                    (Some(app), Some(command)) => format!("runs \"{command}\" in {app}"),
                    _ => format!("starts {}{}", b.start.join(", "), b.commands.iter().map(|(a, c)| format!(", {a} with \"{c}\"")).collect::<String>()),
                };
                println!("{name}: {what}{}", if b.about.is_empty() { String::new() } else { format!(" ({})", b.about) });
            }
            for (name, app) in &p.apps {
                println!("{name}: usually \"{}\", scripts: {}", app.run, list(detect::scripts(&p.root, app).iter().map(|s| &s.name)));
            }
        }
        Do::Button { project, name, start, with, app, command, about, remove } => {
            // Without a terminal it is a program that asks, most likely an agent.
            let agent = !std::io::stdin().is_terminal();
            if remove {
                mcp::remove_button(s, &project, &name, agent)?;
                println!("removed");
                return Ok(());
            }
            let commands = with.iter().map(|w| w.split_once('=').map(|(a, c)| (a.to_string(), c.to_string())).with_context(|| format!("--with {w}: write app=command"))).collect::<Result<_>>()?;
            mcp::set_button(s, &project, &name, Button { about, start, commands, app, command, agent }, None)?;
            println!("saved");
        }
        Do::Press { project, button, env } => {
            share::close_expired(s)?;
            let env = env.map_or_else(|| run::current(s, &project).or_else(|_| mcp::default_env(s, &project)), Ok)?;
            let confirmed = confirm_protected(s, &project, &env, "do this there")?;
            match mcp::press(s, &project, &env, &button, !std::io::stdin().is_terminal(), confirmed, &say)? {
                serde_json::Value::String(_) => println!("done"),
                _ => show(&run::status(s, &project)?)?,
            }
        }
        Do::Restart { project } => {
            let env = run::current(s, &project).or_else(|_| mcp::default_env(s, &project))?;
            let confirmed = confirm_protected(s, &project, &env, "start it")?;
            show(&run::start(s, &project, &env, &Options { confirmed, restart: true, ..Default::default() }, &say)?)?;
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
                show(&run::status(s, &name)?)?;
            }
        }
        Do::Logs { project, part, lines, errors } => println!("{}", run::logs(s, &project, &part, lines, errors)?.trim_end()),
        Do::Env(command) => env(s, command)?,
        Do::Seed { project, env, app, command } => {
            if let (Some(app), Some(command)) = (app, command) {
                mcp::save_seed(s, &project, &env, &app, &command, false)?;
            }
            let running = run::current(s, &project)?;
            if running != env {
                bail!("{project} is running {running}, not {env}. Start {env} first.");
            }
            let confirmed = confirm_protected(s, &project, &env, "run its seed")?;
            println!("{}", run::seed(s, &project, confirmed)?);
        }
        Do::Save { project, env, name } => println!("saved {} service(s). Start again when you like.", run::save(s, &project, &env, &name)?),
        Do::Restore { project, env, name } => {
            confirm(&format!("The current local data of {env} will be replaced by \"{name}\". Type {env} to go on: "), &env)?;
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
            confirm(&format!("Forge will forget {project} and delete the values saved for all of its environments. Type {project} to go on: "), &project)?;
            run::stop(s, &project)?;
            s.change(|state, _| Ok(state.remove_project(&project)))?;
            println!("removed");
        }
        Do::Doctor => doctor(s),
        Do::Serve { pair, home } => {
            if home {
                api::from_window(None, "home", &serde_json::json!({"on": true}))?;
            }
            api::from_window(None, "device_access", &serde_json::json!({"on": true}))?;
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
            // Confirming is for people: an agent could otherwise do it here.
            if args.contains("confirm") && !std::io::stdin().is_terminal() {
                bail!("this needs a person to confirm it, at a terminal or in the Forge window");
            }
            let ask = |op: &str, args: &serde_json::Value| api::from_window(computer.as_deref(), op, args);
            let mut args: serde_json::Value = serde_json::from_str(&args)?;
            if ["press", "button_set", "button_remove", "step_set", "seed"].contains(&op.as_str()) && !std::io::stdin().is_terminal() {
                args["agent"] = true.into();
            }
            let mut answer = ask(&op, &args)?;
            // Follow a longer request to its end.
            while let Some(id) = answer["job"].as_u64() {
                std::thread::sleep(std::time::Duration::from_millis(300));
                let now = ask("job", &serde_json::json!({"id": id}))?;
                if let Some(error) = now["error"].as_str() {
                    bail!("{error}");
                }
                if let Some(result) = now.get("result") {
                    answer = result.clone();
                }
            }
            println!("{answer}");
            while hold {
                std::thread::park();
            }
        }
        Do::MoveFromWsl { distribution } => {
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
            let value = if std::io::stdin().is_terminal() { rpassword::prompt_password(format!("{name}: "))? } else { read_stdin()?.trim_end_matches(['\r', '\n']).to_string() };
            s.change(|state, vault| state.env_mut(&project, &env)?.set(vault, app.as_deref().unwrap_or(ALL_APPS), &name, &value))?;
            println!("saved {name}. Restart to use it.");
        }
        EnvDo::Unset { project, env, name, app } => {
            let gone = s.change(|state, _| Ok(state.env_mut(&project, &env)?.vars.get_mut(app.as_deref().unwrap_or(ALL_APPS)).and_then(|v| v.remove(&name)).is_some()))?;
            if !gone {
                bail!("{env} has no {name} there");
            }
            println!("removed {name}");
        }
        EnvDo::Import { project, env, file, app } => {
            check_app(s, &project, app.as_deref())?;
            let text = if file.as_os_str() == "-" { read_stdin()? } else { std::fs::read_to_string(mcp::given_path(&file.to_string_lossy())).with_context(|| file.display().to_string())? };
            if !s.project(&project)?.envs.contains_key(&env) {
                mcp::add_env(s, &project, &env)?;
            }
            println!("{env}: {}", api::import(s, &project, &env, app.as_deref().unwrap_or(ALL_APPS), &text)?);
        }
        EnvDo::ImportAws { project, prefix, profile, region } => {
            let apps: Vec<String> = s.project(&project)?.apps.keys().cloned().collect();
            let mut envs = BTreeSet::new();
            for saved in aws::saved_envs(&s.docker(&project)?, &prefix, &profile, &region)? {
                let Some(app) = app_for(&apps, &saved.app) else {
                    println!("{}: no app matches \"{}\", skipped", saved.env, saved.app);
                    continue;
                };
                if !s.project(&project)?.envs.contains_key(&saved.env) {
                    mcp::add_env(s, &project, &saved.env)?;
                    // Looks like production: safe until its owner says otherwise.
                    let protect = saved.env.split('-').any(|w| w == "prod" || w == "production");
                    s.change(|state, _| { let e = state.env_mut(&project, &saved.env)?; e.protected = protect; Ok(()) })?;
                }
                println!("{} / {app}: {}", saved.env, api::import(s, &project, &saved.env, app, &saved.text)?);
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
            api::rename_env(s, &project, &env, &to)?;
            println!("{env} is now {to}");
        }
        EnvDo::Protect { project, env, off } => {
            if off {
                confirm(&format!("{env} will start and share without asking. Type {env} to go on: "), &env)?;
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
            s.env(&project, &env)?;
            confirm(&format!("The values, local data and restore points of {env} will be deleted for good. Type {env} to go on: "), &env)?;
            api::remove_env(s, &project, &env)?;
            println!("removed {env}");
        }
    }
    Ok(())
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

/// Needs a person at a terminal, on purpose: scripts and agents can't answer.
fn confirm(question: &str, answer: &str) -> Result<()> {
    if !std::io::stdin().is_terminal() {
        bail!("this needs a person to confirm it, at a terminal or in the Forge window");
    }
    eprint!("{question}");
    std::io::stderr().flush()?;
    let mut line = String::new();
    std::io::stdin().read_line(&mut line)?;
    if line.trim() != answer {
        bail!("nothing was changed");
    }
    Ok(())
}

fn confirm_protected(s: &Store, project: &str, env: &str, what: &str) -> Result<bool> {
    if s.env(project, env)?.protected {
        confirm(&format!("{env} is protected. Type {env} to {what}: "), env)?;
        return Ok(true);
    }
    Ok(false)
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
