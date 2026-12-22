//! Starting, switching and stopping.
//!
//! A running environment is one "pod": a tiny relay container that owns a private network. Apps, local services and
//! AWS tunnels all join it, so they share one `localhost` that no other project sees. The relay is the only thing
//! with ports on this computer, and only on 127.0.0.1.

use crate::docker::{Call, Container, Docker};
use crate::model::{App, Choice, Env, Place, Step, Store, changed, list, lock_named};
use crate::{aws, detect, services, vault};
use anyhow::{Context, Result, bail};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{BufRead, BufReader};
use std::net::TcpListener;
use std::time::{Duration, Instant};

pub const RELAY_IMAGE: &str = "alpine/socat:latest";
const RELAY_FIRST_PORT: u16 = 41000;
const FORGE_VALUES: &str = "forge:services";

pub type Values = BTreeMap<String, String>;
pub type Say<'a> = &'a (dyn Fn(&str) + Sync);

#[derive(Default)]
pub struct Options {
    pub only: Vec<String>,
    /// Another start command than usual, by app.
    pub commands: BTreeMap<String, String>,
    /// A person confirmed the start of a protected environment.
    pub confirmed: bool,
    pub restart: bool,
}

#[derive(Serialize, Clone, Debug)]
pub struct AppStatus {
    pub app: String,
    pub state: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub address: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
}

#[derive(Serialize, Debug)]
pub struct Status {
    pub project: String,
    pub environment: String,
    pub apps: Vec<AppStatus>,
    /// `postgres: local, localhost:55012`
    pub services: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub shared: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
}

pub fn pod_name(project: &str) -> String {
    format!("fg-{project}")
}

fn part_name(project: &str, role: &str, part: &str) -> String {
    format!("fg-{project}.{role}.{part}")
}

fn labels(project: &str, env: &str, role: &str, part: &str) -> Vec<String> {
    [("project", project), ("env", env), ("role", role), ("part", part)].iter().flat_map(|(k, v)| ["--label".to_string(), format!("forge.{k}={v}")]).collect()
}

/// Limits for code that isn't ours: no extra rights, no way to gain them, no flood of processes.
pub fn limits(memory: &str) -> Vec<String> {
    ["--cap-drop", "ALL", "--security-opt", "no-new-privileges", "--pids-limit", "4096", "--memory", memory, "--init"].map(String::from).to_vec()
}

fn data_volume(project: &str, env: &Env, service: &str) -> String {
    format!("fg-data-{project}-{}-{service}", env.id)
}

pub fn port_of(app: &App, values: &Values) -> u16 {
    if app.fixed_port { app.port } else { values.get("PORT").and_then(|p| p.parse().ok()).unwrap_or(app.port) }
}

pub fn place(env: &Env, key: &str, values: &Values, needs: &[String]) -> Place {
    if let Some(place) = env.services.get(key) {
        return *place;
    }
    let port = services::get(key).map_or(0, |s| s.port);
    let tunnel = env.tunnels.iter().any(|(name, t)| name == key || t.port == port || services::uses_port(key, values, needs, t.port));
    let remote = (key == "aws" && env.aws_profile.is_some()) || tunnel || services::is_elsewhere(key, values, needs);
    if remote { Place::Remote } else { Place::Local }
}

struct Plan {
    apps: BTreeMap<String, (App, Values)>,
    local: Vec<String>,
    remote: Vec<String>,
    password: String,
    /// Ports on localhost that lead to another computer.
    tunnels: Vec<u16>,
}

impl Plan {
    /// Everything real that this start connects to.
    fn real(&self, env: &Env) -> Vec<String> {
        let mut out: Vec<String> = self.remote.iter().cloned().chain(env.tunnels.keys().map(|t| format!("tunnel {t}"))).chain(env.aws_profile.iter().map(|_| "AWS".to_string())).collect();
        out.extend(self.apps.values().flat_map(|(_, values)| services::real_systems(values, &self.tunnels)));
        out.sort();
        out.dedup();
        out
    }
    /// Migrations and seeds run only when nothing in the app's variables leads to a database elsewhere.
    fn only_local(&self, name: &str) -> Result<()> {
        let far = services::foreign_databases(&self.apps.get(name).with_context(|| format!("no app \"{name}\""))?.1, &self.tunnels);
        if !far.is_empty() || self.remote.iter().any(|k| services::is_database(k)) {
            bail!("{name} is connected to a remote database{}, and migrations and seeds only run on local ones", if far.is_empty() { String::new() } else { format!(" ({})", far.join(", ")) });
        }
        Ok(())
    }
}

/// What would be opened to the world if this environment ran with its saved settings.
pub fn real_systems(store: &mut Store, project: &str, env_name: &str) -> Result<Vec<String>> {
    let env = store.env(project, env_name)?.clone();
    let commands = store.project(project)?.now.commands.clone();
    Ok(plan(store, project, env_name, &Choice { commands, ..Default::default() })?.real(&env))
}

fn plan(store: &mut Store, project: &str, env_name: &str, choice: &Choice) -> Result<Plan> {
    let only = &choice.only;
    let p = store.project(project)?.clone();
    let env = store.env(project, env_name)?.clone();
    if let Some(unknown) = only.iter().find(|a| !p.apps.contains_key(*a)) {
        bail!("{project} has no app \"{unknown}\". Known: {}", list(p.apps.keys()));
    }
    let mut apps = BTreeMap::new();
    let mut places: BTreeMap<String, Place> = BTreeMap::new();
    for (name, app) in p.apps.iter().filter(|(n, _)| only.is_empty() || only.contains(n)) {
        let values = env.values(&store.vault, name)?;
        for key in &app.needs {
            services::get(key).with_context(|| format!("{name} needs \"{key}\", which Forge doesn't know"))?;
            let here = place(&env, key, &values, &app.needs);
            let entry = places.entry(key.clone()).or_insert(here);
            if here == Place::Remote {
                *entry = Place::Remote;
            }
        }
        let mut app = match choice.commands.get(name) {
            Some(command) => detect::with_command(&p.root, app, command).0,
            None => app.clone(),
        };
        // Judged again at every start: the scripts may have changed since the project was added.
        app.run_changes_database |= detect::run_changes_database(&p.root.join(&app.dir), &app.run);
        apps.insert(name.clone(), (app, values));
    }
    if apps.is_empty() {
        bail!("{project} has no apps to start");
    }
    let pick = |wanted: Place| places.iter().filter(|(_, p)| **p == wanted).map(|(k, _)| k.clone()).collect::<Vec<_>>();
    let (local, remote) = (pick(Place::Local), pick(Place::Remote));

    let password = match env.values(&store.vault, FORGE_VALUES)?.remove("PASSWORD") {
        Some(password) => password,
        None => {
            let password = vault::hex(&vault::random::<16>()?);
            store.change(|s, v| s.env_mut(project, env_name)?.set(v, FORGE_VALUES, "PASSWORD", &password))?;
            password
        }
    };
    for (app, values) in apps.values_mut() {
        services::use_local(app, values, &local, &password);
        if !app.fixed_port {
            values.entry("PORT".into()).or_insert(app.port.to_string());
        }
        // Vite answers only to names it knows; this lets a share on Tailscale through.
        values.entry("__VITE_ADDITIONAL_SERVER_ALLOWED_HOSTS".into()).or_insert(".ts.net".into());
        values.entry("BROWSER".into()).or_insert("none".into());
        if env.aws_profile.is_some() || local.iter().any(|k| k == "aws") {
            for (name, value) in [("AWS_CONFIG_FILE", "/aws/config"), ("AWS_SHARED_CREDENTIALS_FILE", "/aws/none"), ("AWS_SDK_LOAD_CONFIG", "1")] {
                values.insert(name.into(), value.into());
            }
        }
        if let Some(profile) = &env.aws_profile {
            values.entry("AWS_PROFILE".into()).or_insert(profile.clone());
            values.entry("AWS_REGION".into()).or_insert(region(&env));
        }
    }
    Ok(Plan { apps, local, remote, password, tunnels: env.tunnels.values().map(|t| t.port).collect() })
}

fn region(env: &Env) -> String {
    env.aws_region.clone().unwrap_or_else(|| "us-east-1".into())
}

/// Refuses a start that would run migrations or seeds against a database other people use.
fn guard(plan: &Plan) -> Result<()> {
    let databases: Vec<&str> = plan.remote.iter().map(String::as_str).filter(|k| services::is_database(k)).collect();
    for (name, (app, values)) in &plan.apps {
        let mut far: Vec<String> = databases.iter().filter(|d| app.needs.iter().any(|n| n == *d)).map(|d| d.to_string()).collect();
        if far.is_empty() {
            far = services::foreign_databases(values, &plan.tunnels);
        }
        if app.run_changes_database && !far.is_empty() {
            bail!("{name} is started with \"{}\", which also migrates or seeds, and this environment uses a remote database ({}). Nothing was started. Put a start command without migrations in forge.toml, or make the database local.", app.run, far.join(", "));
        }
    }
    Ok(())
}

pub fn start(store: &mut Store, project: &str, env_name: &str, options: &Options, say: Say) -> Result<Status> {
    let d = &store.docker(project)?;
    let env = store.env(project, env_name)?.clone();
    if env.protected && !options.confirmed {
        bail!("{env_name} is protected. A person has to start it: forge start {project} {env_name}");
    }
    let _busy = lock_named(&store.dir, project)?;
    let running = d.containers(Some(project))?;
    let live = running.iter().any(|c| c.role == "pod" && c.running && c.env == env_name);
    let p = store.project(project)?;
    let choice = choose(p, options, live, running.iter().filter(|c| c.role == "app").map(|c| c.part.as_str()));
    let unchanged = p.apps.keys().filter(|a| choice.only.is_empty() || choice.only.contains(a)).all(|a| p.now.commands.get(a) == choice.commands.get(a));
    let plan = plan(store, project, env_name, &choice)?;
    guard(&plan)?;

    let same = live && unchanged
        && plan.apps.keys().all(|a| running.iter().any(|c| c.role == "app" && c.part == *a && c.running && c.env == env_name));
    if same && !options.restart {
        crate::keep::spawn(project)?;
        return status(store, project);
    }
    // Everything that can fail without touching the running environment comes first.
    let used = ports(&plan, &env)?;
    crate::link::make_room(store, &used.iter().filter(|(_, visible)| **visible).map(|(port, _)| *port).collect::<Vec<_>>())?;
    if let Some(profile) = &env.aws_profile {
        aws::check(d, profile)?;
    }
    if !env.tunnels.is_empty() {
        aws::tunnel_image(d)?;
    }
    let fresh = std::sync::Mutex::new(BTreeSet::new());
    let installed = each(plan.apps.iter().collect(), |(name, (app, _))| {
        if install(store, project, name, app, say)? {
            fresh.lock().unwrap_or_else(|e| e.into_inner()).insert(name.clone());
        }
        Ok(())
    });
    let fresh = fresh.into_inner().unwrap_or_else(|e| e.into_inner());
    if !fresh.is_empty() {
        // Set-up steps can write into the packages, and those are new.
        store.change(|s, _| {
            let p = s.projects.get_mut(project).context("project")?;
            let due: Vec<String> = p.init.iter().filter(|s| fresh.contains(&s.app)).map(|s| s.name.clone()).collect();
            p.done.retain(|name, _| !due.contains(name));
            Ok(())
        })?;
    }
    installed?;
    if let Some(old) = running.iter().find(|c| c.role == "pod" && c.env != env_name) {
        say(&format!("stopping {}", old.env));
    }
    clear(store, project)?;
    store.change(|s, _| {
        s.projects.get_mut(project).context("project")?.now = choice;
        Ok(())
    })?;

    let mut notes = Vec::new();
    let mut done = BTreeMap::new();
    let up = bring_up(store, project, env_name, &env, &plan, &used, &mut notes, &mut done, say);
    if !done.is_empty() {
        store.change(|s, _| Ok(s.projects.get_mut(project).map(|p| p.done.extend(done))))?;
    }
    if let Err(error) = up {
        clear(store, project)?;
        changed(&store.dir);
        return Err(error);
    }
    store.change(|s, _| {
        s.projects.get_mut(project).context("project")?.last_env = Some(env_name.into());
        Ok(())
    })?;
    changed(&store.dir);
    crate::keep::spawn(project)?;
    let mut report = status(store, project)?;
    report.notes.extend(notes);
    Ok(report)
}

/// What a start is about. A restart keeps to what runs, and an app or a group joins what runs in the same environment.
fn choose<'a>(p: &crate::model::Project, options: &Options, live: bool, running: impl Iterator<Item = &'a str>) -> Choice {
    let mut choice = Choice { only: options.only.clone(), commands: options.commands.clone(), ports: BTreeMap::new() };
    let again = options.restart && options.only.is_empty() && options.commands.is_empty();
    if live && (again || !options.only.is_empty()) {
        for app in running.filter(|a| p.apps.contains_key(*a)) {
            if !choice.only.iter().any(|a| a == app) {
                choice.only.push(app.into());
                choice.commands.extend(p.now.commands.get(app).map(|c| (app.to_string(), c.clone())));
            }
        }
    }
    for (name, command) in &choice.commands {
        let port = p.apps.get(name).and_then(|app| detect::with_command(&p.root, app, command).1);
        choice.ports.extend(port.map(|port| (name.clone(), port)));
    }
    choice
}

/// What runs now, and one app more: which services are local is decided by all apps together.
fn now_with(p: &crate::model::Project, name: &str) -> Choice {
    let mut choice = p.now.clone();
    choice.only.retain(|a| p.apps.contains_key(a));
    if !choice.only.is_empty() && !choice.only.iter().any(|a| a == name) {
        choice.only.push(name.into());
    }
    choice
}

/// Ports inside the pod: `true` for ports a browser uses, which keep their number on this computer when free.
fn ports(plan: &Plan, env: &Env) -> Result<BTreeMap<u16, bool>> {
    let mut owners: BTreeMap<u16, String> = BTreeMap::new();
    let mut claim = |port: u16, owner: String| match owners.insert(port, owner.clone()) {
        Some(other) => bail!("{other} and {owner} both use port {port}. Give one of them another port."),
        None => Ok(()),
    };
    for (name, (app, values)) in &plan.apps {
        claim(port_of(app, values), name.clone())?;
    }
    for key in &plan.local {
        claim(services::get(key).context("service")?.port, format!("the local {key}"))?;
    }
    for (name, tunnel) in &env.tunnels {
        claim(tunnel.port, format!("tunnel {name}"))?;
    }
    let mut out: BTreeMap<u16, bool> = plan.local.iter().filter_map(|k| services::get(k)).map(|s| (s.port, false)).collect();
    for (app, values) in plan.apps.values() {
        out.insert(port_of(app, values), true);
        let sockets = values.iter().filter(|(k, _)| k.contains("SOCKET") && k.ends_with("PORT")).filter_map(|(_, v)| v.parse().ok());
        for port in app.extra_ports.iter().copied().chain(sockets) {
            out.insert(port, true);
        }
    }
    Ok(out)
}

fn free_port(wanted: Option<u16>, busy: &[u16]) -> Result<u16> {
    if let Some(port) = wanted.filter(|p| !busy.contains(p)) {
        // Windows lets go of a port in WSL up to a second after its container is gone.
        let end = Instant::now() + Duration::from_secs(3);
        loop {
            if TcpListener::bind(("127.0.0.1", port)).is_ok() {
                return Ok(port);
            }
            if Instant::now() > end {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    loop {
        let port = TcpListener::bind(("127.0.0.1", 0))?.local_addr()?.port();
        if !busy.contains(&port) {
            return Ok(port);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn bring_up(store: &Store, project: &str, env_name: &str, env: &Env, plan: &Plan, used: &BTreeMap<u16, bool>, notes: &mut Vec<String>, done: &mut BTreeMap<String, String>, say: Say) -> Result<()> {
    let d = &store.docker(project)?;
    let pod = pod_name(project);
    let network = format!("container:{pod}");
    // A network of its own: containers of other projects can't reach this one's databases.
    d.run(&["network", "create", "--label", &format!("forge.project={project}"), &pod])?;
    let mut args: Vec<String> = ["run", "-d", "--name", &pod, "--network", &pod, "--entrypoint", "sh"].map(String::from).to_vec();
    args.extend(labels(project, env_name, "pod", ""));
    args.extend(limits("128m"));
    args.extend(["--mount".into(), format!("type=volume,source={pod}-aws,target=/aws")]);
    let busy = d.busy_ports();
    let (mut relays, mut pairs) = (String::new(), Vec::new());
    for (i, (inside, visible)) in used.iter().enumerate() {
        let outside = free_port(visible.then_some(*inside), &busy)?;
        if *visible && outside != *inside {
            let by = crate::net::who_has(*inside).map_or(String::new(), |who| format!(" by {who}"));
            notes.push(format!("port {inside} is taken on this computer{by}, so it is {outside} instead. Anything in the browser that calls localhost:{inside} won't reach this project."));
        }
        let relay = RELAY_FIRST_PORT + i as u16;
        relays += &format!("socat TCP-LISTEN:{relay},fork,reuseaddr TCP:localhost:{inside} 2>/dev/null & ");
        args.extend(["-p".into(), format!("127.0.0.1:{outside}:{relay}")]);
        pairs.push(format!("{inside}={outside}"));
    }
    if !plan.real(env).is_empty() {
        args.extend(["--label".into(), "forge.real=yes".into()]);
    }
    args.extend(["--label".into(), format!("forge.ports={}", pairs.join(",")), RELAY_IMAGE.into(), "-c".into(), format!("{relays}wait")]);
    d.run(&args)?;

    let named: Vec<String> = plan.apps.values().flat_map(|(app, values)| app.aws_profiles.iter().cloned().chain(values.get("AWS_PROFILE").cloned())).collect::<BTreeSet<_>>().into_iter().collect();
    match &env.aws_profile {
        Some(profile) => aws::give(d, &pod, profile, &region(env), &named)?,
        None => aws::give_local(d, &pod, &region(env), &named)?,
    }

    for (name, tunnel) in &env.tunnels {
        say(&format!("opening tunnel {name}"));
        let container = part_name(project, "tunnel", name);
        let mut args: Vec<String> = ["run", "-d", "--name", &container, "--network", &network, "--entrypoint", "sh"].map(String::from).to_vec();
        args.extend(labels(project, env_name, "tunnel", name));
        args.extend(limits("512m"));
        for pair in ["AWS_CONFIG_FILE=/aws/config", "AWS_SHARED_CREDENTIALS_FILE=/aws/none", &format!("AWS_REGION={}", region(env))] {
            args.extend(["-e".into(), pair.into()]);
        }
        args.extend(["--mount".into(), format!("type=volume,source={pod}-aws,target=/aws,readonly"), aws::TUNNEL_IMAGE.into(), "-c".into(), aws::tunnel_command(tunnel)?]);
        d.run(&args)?;
    }
    for (name, tunnel) in &env.tunnels {
        if !wait(Duration::from_secs(45), || listening(d, &pod, tunnel.port)) {
            let log = d.logs(&part_name(project, "tunnel", name), 8).unwrap_or_default();
            bail!("tunnel {name} didn't open.\n{}", log.trim());
        }
    }

    // Images can be large: fetch them side by side, then start in order.
    say(&format!("local services: {}", if plan.local.is_empty() { "none".into() } else { plan.local.join(", ") }));
    each(plan.local.iter().collect(), |key| start_service(d, project, env_name, env, key, &plan.password))?;

    if plan.local.iter().any(|k| k == "postgres") {
        prepare_postgres(d, project, plan)?;
    }
    if plan.local.iter().any(|k| k == "aws") {
        let buckets: BTreeSet<&String> = plan.apps.values().flat_map(|(_, values)| values).filter(|(k, _)| k.contains("BUCKET")).map(|(_, v)| v).filter(|v| v.len() > 2 && v.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "-.".contains(c)) && !v.starts_with('-')).collect();
        for bucket in buckets {
            // Fails when it exists already.
            d.run(&["exec", &part_name(project, "service", "aws"), "awslocal", "s3", "mb", &format!("s3://{bucket}")]).ok();
        }
    }
    set_up(store, project, env_name, env, plan, done, say)?;
    let local_database = plan.local.iter().any(|k| services::is_database(k));
    let remote_database = plan.remote.iter().any(|k| services::is_database(k));
    each(plan.apps.iter().collect(), |(name, (app, values))| {
        if let Some(command) = app.migrate.as_ref().filter(|_| local_database && !remote_database && app.needs.iter().any(|n| services::is_database(n))) {
            plan.only_local(name)?;
            say(&format!("{name}: preparing the local database"));
            once(store, project, name, app, values, command, true).with_context(|| format!("{name}: \"{command}\" failed"))?;
        }
        start_app(store, project, env_name, name, app, values)
    })?;
    each(plan.apps.iter().collect(), |(name, (app, values))| {
        say(&format!("{name}: waiting for port {}", port_of(app, values)));
        let container = part_name(project, "app", name);
        wait(Duration::from_secs(180), || listening(d, &pod, port_of(app, values)) || !is_running(d, &container));
        Ok(())
    })?;
    Ok(())
}

/// What a step was done for: its command and what it reads.
fn mark_of(root: &std::path::Path, app: &App, step: &Step) -> String {
    let mut hasher = DefaultHasher::new();
    (&step.command, &app.image).hash(&mut hasher);
    for file in &step.from {
        (file, std::fs::read(root.join(&app.dir).join(file)).ok()).hash(&mut hasher);
    }
    format!("{:x}", hasher.finish())
}

/// Whether a set-up step runs before the next start.
pub fn is_due(p: &crate::model::Project, step: &Step) -> bool {
    let Some(app) = p.apps.get(&step.app) else { return false };
    p.done.get(&step.name) != Some(&mark_of(&p.root, app, step)) || step.makes.iter().any(|m| !p.root.join(&app.dir).join(m).exists())
}

/// Does what a fresh clone needs, one step after the other. Local databases run already.
fn set_up(store: &Store, project: &str, env_name: &str, env: &Env, plan: &Plan, done: &mut BTreeMap<String, String>, say: Say) -> Result<()> {
    let p = store.project(project)?;
    for step in p.init.iter().filter(|s| plan.apps.contains_key(&s.app) && is_due(p, s)) {
        say(&format!("set-up: {}", step.name));
        let (app, all) = &plan.apps[&step.app];
        let dir = p.root.join(&app.dir);
        if detect::run_changes_database(&dir, &step.command) {
            plan.only_local(&step.app)?;
        }
        let real = plan.real(env);
        let apart = step.agent && !real.is_empty();
        let (held, values) = if step.agent { without_secrets(store, project, env_name, &step.app, all)? } else { (Values::new(), all.clone()) };
        once(store, project, &step.app, app, &values, &step.command, !apart).map_err(|error| {
            let mut hint = String::new();
            if !held.is_empty() {
                hint += &format!("\nIt ran without your secrets ({}), because it wasn't written by you. Edit the step and save it to make it yours.", list(held.keys()));
            }
            if apart {
                hint += &format!("\nIt ran apart from {}, for the same reason.", real.join(", "));
            }
            error.context(format!("the set-up step \"{}\" failed{hint}", step.name))
        })?;
        if let Some(missing) = step.makes.iter().find(|m| !dir.join(m).exists()) {
            bail!("the set-up step \"{}\" ended well but didn't make {missing}", step.name);
        }
        done.insert(step.name.clone(), mark_of(&p.root, &p.apps[&step.app], step));
    }
    Ok(())
}

/// Runs a step for every item at the same time and returns the first error.
fn each<T: Send>(items: Vec<T>, step: impl Fn(T) -> Result<()> + Sync) -> Result<()> {
    std::thread::scope(|scope| {
        let running: Vec<_> = items.into_iter().map(|item| scope.spawn(|| step(item))).collect();
        running.into_iter().map(|t| t.join().unwrap_or_else(|_| bail!("a step stopped unexpectedly"))).collect::<Vec<_>>().into_iter().collect()
    })
}

fn wait(limit: Duration, ready: impl Fn() -> bool) -> bool {
    let end = Instant::now() + limit;
    loop {
        if ready() {
            return true;
        }
        if Instant::now() > end {
            return false;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

fn listening(d: &Docker, pod: &str, port: u16) -> bool {
    // nc tries only the first address of "localhost", and apps listen on either one.
    d.run(&["exec", pod, "sh", "-c", &format!("nc -z 127.0.0.1 {port} || nc -z ::1 {port}")]).is_ok()
}

fn is_running(d: &Docker, container: &str) -> bool {
    d.run(&["inspect", "--format", "{{.State.Running}}", container]).is_ok_and(|s| s == "true")
}

fn start_service(d: &Docker, project: &str, env_name: &str, env: &Env, key: &str, password: &str) -> Result<()> {
    let service = services::get(key).context("service")?;
    let container = part_name(project, "service", key);
    let values = services::container_env(key, password);
    let mut args: Vec<String> = ["run", "-d", "--name", &container, "--network", &format!("container:{}", pod_name(project)), "--memory", service.memory].map(String::from).to_vec();
    args.extend(labels(project, env_name, "service", key));
    args.extend(["--mount".into(), format!("type=volume,source={},target={}", data_volume(project, env, key), service.data)]);
    args.extend(values.keys().flat_map(|k| ["-e".to_string(), k.clone()]));
    args.push(service.image.into());
    args.extend(service.command.iter().map(|c| c.to_string()));
    d.call(&args, Call { env: Some(&values), ..Default::default() })?;
    service_ready(d, project, key)
}

fn service_ready(d: &Docker, project: &str, key: &str) -> Result<()> {
    let service = services::get(key).context("service")?;
    let container = part_name(project, "service", key);
    let mut check = vec!["exec", container.as_str()];
    check.extend(service.ready);
    let ready = wait(Duration::from_secs(120), || d.run(&check).is_ok() || !is_running(d, &container));
    if !ready || !is_running(d, &container) {
        bail!("the local {key} didn't start.\n{}", d.logs(&container, 15).unwrap_or_default().trim());
    }
    Ok(())
}

/// What a cloud database usually has before the first migration: common extensions, and the schemas that apps name
/// in variables such as DB_SCHEMA.
fn prepare_postgres(d: &Docker, project: &str, plan: &Plan) -> Result<()> {
    let mut sql: String = ["vector", "pg_trgm", "unaccent", "fuzzystrmatch", "uuid-ossp", "pgcrypto", "citext"].map(|e| format!("create extension if not exists \"{e}\" schema public;")).concat();
    let schemas = plan.apps.values().flat_map(|(_, values)| values).filter(|(k, _)| k.ends_with("_SCHEMA") && ["DB", "POSTGRES", "PG", "DATABASE"].iter().any(|w| k.contains(w))).map(|(_, v)| v);
    for name in schemas.filter(|v| !v.is_empty() && v.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')).collect::<BTreeSet<_>>() {
        sql += &format!("create schema if not exists \"{name}\";");
    }
    d.run(&["exec", "-e", "PGOPTIONS=--client-min-messages=warning", &part_name(project, "service", "postgres"), "psql", "-q", "-h", "127.0.0.1", "-U", services::USER, "-d", services::DATABASE, "-c", &sql]).map(|_| ())
}

/// Source folder, packages and working folder, the same for installing, one-off commands and the app itself.
fn workspace(store: &Store, project: &str, name: &str, app: &App) -> Result<Vec<String>> {
    let d = &store.docker(project)?;
    // Checked before every container: a folder may have become a link to somewhere else since the project was added.
    let root = d.real_path(&store.project(project)?.root)?;
    let (base, dir) = (d.real_path(&root.join(app.base.as_deref().unwrap_or(&app.dir)))?, d.real_path(&root.join(&app.dir))?);
    if let Some(outside) = [&base, &dir].into_iter().find(|p| !p.starts_with(&root)) {
        bail!("{name}: its folder leads outside the project, to {}", outside.display());
    }
    let inner = dir.strip_prefix(&base).with_context(|| format!("{name}: its folder isn't inside its base"))?.to_string_lossy().replace('\\', "/");
    let inside = if inner.is_empty() { "/app".to_string() } else { format!("/app/{inner}") };
    let mut args = vec!["--mount".to_string(), d.bind(&base, "/app", false)?, "-w".into(), inside.clone(), "-e".into(), "HOME=/tmp".into()];
    if let Some(user) = d.user(&store.dir) {
        args.extend(["--user".into(), user]);
    }
    if let Some(packages) = &app.packages {
        std::fs::create_dir_all(base.join(packages))?;
        args.extend(["--mount".into(), format!("type=volume,source={},target=/app/{packages}", packages_volume(project, name))]);
    }
    let empty = store.empty_file()?;
    for file in d.env_files(&base)? {
        args.extend(["--mount".into(), d.bind(&empty, &format!("/app/{file}"), true)?]);
    }
    Ok(args)
}

fn packages_volume(project: &str, app: &str) -> String {
    format!("fg-packages-{project}-{app}")
}

/// Packages run their own code while installing, so this container gets none of the environment's values and isn't
/// on the project's network. Answers whether they were installed now.
fn install(store: &Store, project: &str, name: &str, app: &App, say: Say) -> Result<bool> {
    let d = &store.docker(project)?;
    let (Some(command), Some(packages)) = (&app.install, &app.packages) else { return Ok(false) };
    let base = store.project(project)?.root.join(app.base.as_deref().unwrap_or(&app.dir));
    let mounts = workspace(store, project, name, app)?;
    let mut hasher = DefaultHasher::new();
    (command, &app.image).hash(&mut hasher);
    for file in &app.lock_files {
        std::fs::read(base.join(file)).with_context(|| format!("{name}: {file}"))?.hash(&mut hasher);
    }
    let mark = format!(".forge-{:x}", hasher.finish());
    let volume = packages_volume(project, name);
    let own = d.user(&store.dir).map_or(String::new(), |u| format!("chown {u} /v; "));
    let check = format!("{own}test -f /v/{mark}");
    if d.run(&["run", "--rm", "--mount", &format!("type=volume,source={volume},target=/v"), "--entrypoint", "sh", RELAY_IMAGE, "-c", &check]).is_ok() {
        return Ok(false);
    }
    say(&format!("{name}: installing packages (only when they change)"));
    // One that was cut off may still be there.
    d.remove(&[part_name(project, "install", name)])?;
    let mut args: Vec<String> = ["run", "--rm", "--name", &part_name(project, "install", name), "-e", "HUSKY=0", "-e", "PUPPETEER_SKIP_DOWNLOAD=true"].map(String::from).to_vec();
    args.extend(labels(project, "", "install", name));
    args.extend(limits(app.memory.as_deref().unwrap_or("4g")));
    args.extend(mounts);
    if app.base.is_some() {
        args.extend(["-w".into(), "/app".into()]);
    }
    args.extend([app.image.clone(), "sh".into(), "-c".into(), format!("rm -f {packages}/.forge-*; {{ {command}; }} 2>&1 && touch {packages}/{mark} || {{ echo install failed; exit 1; }}")]);
    let out = d.output("docker", &args, &Call::default())?;
    if !out.status.success() {
        let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        // npm says what is wrong first and prints pages of help after it.
        let errors: Vec<&str> = text.lines().filter(|l| l.to_lowercase().contains("err") && l.trim() != "npm error").take(12).collect();
        bail!("{name}: installing packages failed.\n{}", if errors.is_empty() { last_lines(&text, 15) } else { errors.join("\n") });
    }
    Ok(true)
}

/// Runs one command with an app's code, values and network, and waits for it.
/// `inside`: in the project's own network, where its databases and everything it is connected to are.
fn once(store: &Store, project: &str, name: &str, app: &App, values: &Values, command: &str, inside: bool) -> Result<String> {
    let d = &store.docker(project)?;
    let mut args: Vec<String> = ["run", "--rm", "--name", &part_name(project, "once", name)].map(String::from).to_vec();
    args.extend(labels(project, "", "once", name));
    args.extend(limits(app.memory.as_deref().unwrap_or("4g")));
    args.extend(workspace(store, project, name, app)?);
    if inside {
        args.extend(["--network".into(), format!("container:{}", pod_name(project)), "--mount".into(), format!("type=volume,source={}-aws,target=/aws,readonly", pod_name(project))]);
    }
    args.extend(values.keys().flat_map(|k| ["-e".to_string(), k.clone()]));
    args.extend([app.image.clone(), "sh".into(), "-c".into(), format!("{{ {command}\n}} 2>&1 || {{ echo \"(ended with an error)\"; exit 1; }}")]);
    let out = d.output("docker", &args, &Call { env: Some(values), ..Default::default() })?;
    let text = mask(&format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)), values);
    if !out.status.success() {
        bail!("{}", last_lines(&text, 25));
    }
    Ok(last_lines(&text, 10))
}

fn start_app(store: &Store, project: &str, env_name: &str, name: &str, app: &App, values: &Values) -> Result<()> {
    let d = &store.docker(project)?;
    let pod = pod_name(project);
    let mut args: Vec<String> = ["run", "-d", "--name", &part_name(project, "app", name), "--network", &format!("container:{pod}")].map(String::from).to_vec();
    args.extend(labels(project, env_name, "app", name));
    args.extend(limits(app.memory.as_deref().unwrap_or("4g")));
    args.extend(workspace(store, project, name, app)?);
    args.extend(["--mount".into(), format!("type=volume,source={pod}-aws,target=/aws,readonly")]);
    args.extend(values.keys().flat_map(|k| ["-e".to_string(), k.clone()]));
    args.extend([app.image.clone(), "sh".into(), "-c".into(), app.run.clone()]);
    d.call(&args, Call { env: Some(values), ..Default::default() }).map(|_| ())
}

/// Starts one app again with some text in its values replaced. Used when sharing.
pub fn replace_app(store: &mut Store, project: &str, name: &str, swaps: &[(String, String)]) -> Result<()> {
    let d = &store.docker(project)?;
    let env_name = current(store, project)?;
    let choice = now_with(store.project(project)?, name);
    let mut plan = plan(store, project, &env_name, &choice)?;
    guard(&plan)?;
    let (app, mut values) = plan.apps.remove(name).with_context(|| format!("no app \"{name}\""))?;
    for value in values.values_mut() {
        for (from, to) in swaps {
            *value = value.replace(from, to);
        }
    }
    d.remove(&[part_name(project, "app", name)])?;
    start_app(store, project, &env_name, name, &app, &values)?;
    let container = part_name(project, "app", name);
    wait(Duration::from_secs(120), || listening(d, &pod_name(project), port_of(&app, &values)) || !is_running(d, &container));
    Ok(())
}

/// The environment that is running now.
pub fn current(store: &Store, project: &str) -> Result<String> {
    let d = &store.docker(project)?;
    d.containers(Some(project))?.into_iter().find(|c| c.role == "pod" && c.running).map(|c| c.env).with_context(|| format!("{project} isn't running"))
}

fn clear(store: &mut Store, project: &str) -> Result<()> {
    let d = &store.docker(project)?;
    crate::share::close_tailnet(store, project)?;
    // The pod goes last: the others live in its network.
    let (pods, parts): (Vec<Container>, Vec<Container>) = d.containers(Some(project))?.into_iter().partition(|c| c.role == "pod");
    let (services, parts): (Vec<Container>, Vec<Container>) = parts.into_iter().partition(|c| c.role == "service");
    d.remove(&parts.into_iter().map(|c| c.name).collect::<Vec<_>>())?;
    // Databases get time to write everything down.
    let services: Vec<String> = services.into_iter().map(|c| c.name).collect();
    if !services.is_empty() {
        d.run(&[vec!["stop".to_string(), "-t".into(), "15".into()], services.clone()].concat())?;
        d.remove(&services)?;
    }
    d.remove(&pods.into_iter().map(|c| c.name).collect::<Vec<_>>())?;
    let volume = format!("{}-aws", pod_name(project));
    if d.run(&["volume", "inspect", "--format", "ok", &volume]).is_ok() {
        d.run(&["volume", "rm", &volume])?;
    }
    let network = pod_name(project);
    if d.run(&["network", "inspect", "--format", "ok", &network]).is_ok() {
        d.run(&["network", "rm", &network])?;
    }
    Ok(())
}

/// Stops everything of a project. Local data stays.
pub fn stop(store: &mut Store, project: &str) -> Result<()> {
    store.project(project)?;
    let _busy = lock_named(&store.dir, project)?;
    let end = clear(store, project);
    changed(&store.dir);
    end
}

/// Port inside the pod to port on this computer.
pub fn pairs(ports: &str) -> BTreeMap<u16, u16> {
    ports.split(',').filter_map(|p| p.split_once('=')).filter_map(|(a, b)| Some((a.parse().ok()?, b.parse().ok()?))).collect()
}

pub fn status(store: &Store, project: &str) -> Result<Status> {
    let d = &store.docker(project)?;
    let p = store.project(project)?;
    let all = d.containers(Some(project))?;
    let Some(pod) = all.iter().find(|c| c.role == "pod" && c.running) else {
        return Ok(Status { project: project.into(), environment: "not running".into(), apps: vec![], services: vec![], shared: crate::share::open_links(store, project, &all), notes: vec![] });
    };
    let outside = pairs(&pod.ports);
    let env = store.env(project, &pod.env)?;
    let mut apps = Vec::new();
    for c in all.iter().filter(|c| c.role == "app") {
        let Some(app) = p.app_now(&c.part) else { continue };
        let port = port_of(&app, &env.values(&store.vault, &c.part)?);
        let address = outside.get(&port).map(|p| format!("http://localhost:{p}"));
        apps.push(if !c.running {
            let text = logs(store, project, &c.part, 200, true)?;
            AppStatus { app: c.part.clone(), state: "stopped with an error".into(), address: None, problem: Some(text) }
        } else if listening(d, &pod.name, port) {
            AppStatus { app: c.part.clone(), state: "running".into(), address, problem: None }
        } else {
            AppStatus { app: c.part.clone(), state: "starting".into(), address, problem: None }
        });
    }
    let mut services: Vec<String> = all
        .iter()
        .filter(|c| c.role == "service")
        .map(|c| {
            let at = services::get(&c.part).and_then(|s| outside.get(&s.port)).map_or(String::new(), |p| format!(", localhost:{p}"));
            format!("{}: local{at}{}", c.part, if c.running { "" } else { " (stopped)" })
        })
        .collect();
    services.extend(all.iter().filter(|c| c.role == "tunnel").map(|c| format!("{}: tunnel{}", c.part, if c.running { "" } else { " (stopped)" })));
    Ok(Status { project: project.into(), environment: pod.env.clone(), apps, services, shared: crate::share::open_links(store, project, &all), notes: vec![] })
}

pub fn logs(store: &Store, project: &str, part: &str, lines: usize, errors: bool) -> Result<String> {
    let d = &store.docker(project)?;
    let all = d.containers(Some(project))?;
    let found = all.iter().find(|c| c.part == part && ["app", "service", "tunnel"].contains(&c.role.as_str())).with_context(|| format!("{part} isn't running in {project}"))?;
    let mut values = store.env(project, &found.env)?.values(&store.vault, part)?;
    values.extend(store.env(project, &found.env)?.values(&store.vault, FORGE_VALUES)?);
    // What the running container was started with can differ from what is saved by now.
    let started: Vec<String> = serde_json::from_str(&d.run(&["inspect", "--format", "{{json .Config.Env}}", &found.name])?)?;
    let started: Values = started.iter().filter_map(|pair| pair.split_once('=')).map(|(k, v)| (k.into(), v.into())).collect();
    let text = mask(&mask(&d.logs(&found.name, if errors { 1000 } else { lines })?, &values), &started);
    if !errors {
        return Ok(text);
    }
    let picked = only_errors(&text);
    let shown = if picked.is_empty() { last_lines(&text, 10) } else { last_lines(&picked, lines.min(30)) };
    Ok(match explain(&shown) {
        Some(reason) => format!("{reason}\n{shown}"),
        None => shown,
    })
}

/// Judged by the name, or by a value that looks like a random token.
fn sensitive(name: &str, value: &str) -> bool {
    let upper = name.to_uppercase();
    let named = detect::looks_secret(name) || ["PWD", "DSN", "WEBHOOK", "PRIVATE", "SALT", "SIGNING", "CERT"].iter().any(|w| upper.contains(w)) || upper.ends_with("AUTH");
    let token = value.len() >= 20
        && (value.starts_with("eyJ") || value.chars().all(|c| c.is_ascii_alphanumeric() || "-_+/=".contains(c)))
        && !value.starts_with('/')
        && value.chars().any(|c| c.is_ascii_digit())
        && value.chars().any(|c| c.is_ascii_alphabetic());
    value.len() >= 6 && !["PWD", "OLDPWD"].contains(&name) && (named || token)
}

/// Hides known secrets, also when an app prints them itself.
pub fn mask(text: &str, values: &Values) -> String {
    let chosen: Vec<(&str, &str)> = values.iter().filter(|(k, v)| sensitive(k, v)).map(|(k, v)| (k.as_str(), v.as_str())).collect();
    // As written in JSON, and line by line: a log can cut a key file in the middle.
    let escaped: Vec<(&str, String)> = chosen.iter().map(|(k, v)| (*k, serde_json::to_string(v).unwrap_or_default().trim_matches('"').to_string())).collect();
    let mut secrets: Vec<(&str, &str)> = chosen.clone();
    secrets.extend(escaped.iter().filter(|(_, v)| v.len() >= 6).map(|(k, v)| (*k, v.as_str())));
    secrets.extend(chosen.iter().filter(|(_, v)| v.contains('\n')).flat_map(|(k, v)| v.lines().filter(|l| l.trim().len() >= 12).map(|l| (*k, l.trim()))));
    for (name, value) in values {
        // postgres://user:password@host
        if let Some((_, password)) = value.split_once("://").and_then(|(_, r)| r.rsplit_once('@')).and_then(|(login, _)| login.split_once(':')) {
            if password.len() >= 4 {
                secrets.push((name, password));
            }
        }
    }
    secrets.sort_by_key(|(_, v)| std::cmp::Reverse(v.len()));
    let mut out = text.to_string();
    for (name, value) in secrets {
        out = out.replace(value, &format!("[{name}]"));
    }
    out
}

fn only_errors(text: &str) -> String {
    let marks = ["error", "exception", "fatal", "failed", "econnrefused", "cannot find", "traceback", "panic", "denied"];
    text.lines().filter(|l| { let l = l.to_lowercase(); marks.iter().any(|m| l.contains(m)) }).collect::<Vec<_>>().join("\n")
}

fn last_lines(text: &str, count: usize) -> String {
    let lines: Vec<&str> = text.trim_end().lines().collect();
    lines[lines.len().saturating_sub(count)..].join("\n")
}

/// The usual reasons an app doesn't start, in plain words.
pub fn explain(log: &str) -> Option<&'static str> {
    let l = log.to_lowercase();
    let any = |words: &[&str]| words.iter().any(|w| l.contains(w));
    Some(if any(&["eaddrinuse"]) {
        "Two programs in this project use the same port. Change one of them."
    } else if any(&["expiredtoken", "token has expired", "security token included in the request is expired"]) {
        "The AWS sign-in has ended. Run forge login for this environment."
    } else if any(&["credentialsprovidererror", "could not load credentials"]) {
        "The app found no AWS credentials. Give this environment an AWS profile."
    } else if any(&["password authentication failed", "wrongpass", "access denied for user"]) {
        "The database refused the user name or password saved in this environment."
    } else if any(&["econnrefused", "connection refused"]) {
        "The app can't reach something it needs: a tunnel or a local service is missing."
    } else if any(&["enotfound", "name or service not known", "getaddrinfo"]) {
        "An address in this environment's variables doesn't exist or needs a VPN."
    } else if any(&["cannot find module", "modulenotfounderror", "err_module_not_found"]) {
        "A package is missing from the project's package list."
    } else if any(&["does not exist", "no such table"]) && any(&["relation", "table", "column"]) {
        "The database is missing tables. It needs its migrations or a seed."
    } else if any(&["heap out of memory", "out of memory"]) {
        "The app ran out of memory. Raise \"memory\" for it in forge.toml."
    } else {
        return None;
    })
}

/// Runs the saved seed, or saves a new one first. Only against local databases.
/// `confirmed`: a person agreed to run it in a protected environment.
pub fn seed(store: &mut Store, project: &str, confirmed: bool) -> Result<String> {
    let env_name = current(store, project)?;
    if store.env(project, &env_name)?.protected && !confirmed {
        bail!("{env_name} is protected. A person has to run its seed: forge seed {project} {env_name}");
    }
    let seed = store.env(project, &env_name)?.seed.clone().with_context(|| format!("{env_name} has no seed yet. Save one: forge seed {project} {env_name} --app <app> --command \"<command>\""))?;
    let plan = plan(store, project, &env_name, &Choice::default())?;
    plan.only_local(&seed.app)?;
    let (app, values) = plan.apps.get(&seed.app).with_context(|| format!("no app \"{}\"", seed.app))?;
    if !seed.agent {
        return once(store, project, &seed.app, app, values, &seed.command, true);
    }
    let (held, values) = without_secrets(store, project, &env_name, &seed.app, values)?;
    once(store, project, &seed.app, app, &values, &seed.command, true).map_err(|error| {
        let hint = if held.is_empty() { String::new() } else { format!("\nA seed written by an agent runs without your secrets ({}). If it needs them, a person can save it: forge seed {project} {env_name} --app {} --command \"…\"", list(held.keys()), seed.app) };
        error.context(format!("the seed failed{hint}"))
    })
}

/// Splits an app's values into the user's own secrets and the rest.
fn without_secrets(store: &Store, project: &str, env_name: &str, app: &str, values: &Values) -> Result<(Values, Values)> {
    let saved = store.env(project, env_name)?.values(&store.vault, app)?;
    Ok(values.clone().into_iter().partition(|(k, v)| saved.get(k) == Some(v) && (sensitive(k, v) || mask(v, &[(k.clone(), v.clone())].into()) != *v)))
}

/// A command that runs once and ends, such as a build.
pub struct Task<'a> {
    pub app: &'a str,
    pub command: &'a str,
    /// Written by an agent or a stranger: it runs without the user's secrets, and away from anything real.
    pub foreign: bool,
    /// An agent asks for it now.
    pub by_agent: bool,
    /// A person agreed to run it in a protected environment.
    pub confirmed: bool,
}

const TASK_LIMIT: Duration = Duration::from_secs(60 * 60);

/// Runs a command with an app's code and variables, and says its output as it comes. The project may run or not.
pub fn task(store: &mut Store, project: &str, env_name: &str, task: &Task, say: Say) -> Result<String> {
    let d = &store.docker(project)?;
    let env = store.env(project, env_name)?.clone();
    if env.protected && !task.confirmed {
        bail!("{env_name} is protected, so a person has to do this");
    }
    let name = task.app;
    let dir = {
        let p = store.project(project)?;
        p.root.join(&p.apps.get(name).with_context(|| format!("no app \"{name}\""))?.dir)
    };
    let live = current(store, project).is_ok_and(|c| c == env_name);
    let plan = plan(store, project, env_name, &if live { now_with(store.project(project)?, name) } else { Choice::default() })?;
    if detect::run_changes_database(&dir, task.command) {
        plan.only_local(name)?;
        if !live {
            bail!("\"{}\" works on the database. Start {project} in {env_name} first.", task.command);
        }
    }
    let real = plan.real(&env);
    if task.by_agent && !task.foreign && !real.is_empty() {
        bail!("{env_name} is connected to {}, so a person has to press this", real.join(", "));
    }
    let (app, all) = plan.apps.get(name).context("app")?;
    let (held, values) = if task.foreign { without_secrets(store, project, env_name, name, all)? } else { (Values::new(), all.clone()) };
    let container = part_name(project, "task", name);
    if is_running(d, &container) {
        bail!("something is still running in {name}. Stop it first.");
    }
    d.remove(std::slice::from_ref(&container))?;
    install(store, project, name, app, say)?;

    // In the project's own network it reaches the databases, and everything else the environment is connected to.
    let inside = live && !(task.foreign && !real.is_empty());
    let mut args: Vec<String> = ["run", "--rm", "--name", &container, "-e", "NO_COLOR=1"].map(String::from).to_vec();
    args.extend(labels(project, env_name, "task", name));
    args.extend(limits(app.memory.as_deref().unwrap_or("4g")));
    args.extend(workspace(store, project, name, app)?);
    if inside {
        args.extend(["--network".into(), format!("container:{}", pod_name(project)), "--mount".into(), format!("type=volume,source={}-aws,target=/aws,readonly", pod_name(project))]);
    }
    args.extend(values.keys().flat_map(|k| ["-e".to_string(), k.clone()]));
    args.extend([app.image.clone(), "sh".into(), "-c".into(), format!("{{ {}\n}} 2>&1", task.command)]);
    let mut child = d.start("docker", &args, &Call { env: Some(&values), ..Default::default() })?.0;
    let errors = child.stderr.take().context("output")?;
    let errors = std::thread::spawn(move || std::io::read_to_string(errors).unwrap_or_default());
    let (send, lines) = std::sync::mpsc::channel();
    let out = child.stdout.take().context("output")?;
    std::thread::spawn(move || {
        for line in BufReader::new(out).split(b'\n').map_while(|l| l.ok()) {
            if send.send(String::from_utf8_lossy(&line).trim_end().to_string()).is_err() {
                break;
            }
        }
    });
    let end = Instant::now() + TASK_LIMIT;
    let mut tail: VecDeque<String> = VecDeque::new();
    let mut late = false;
    loop {
        match lines.recv_timeout(end.saturating_duration_since(Instant::now())) {
            Ok(line) => {
                let line = mask(&line, all);
                say(&line);
                tail.push_back(line);
                if tail.len() > 40 {
                    tail.pop_front();
                }
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                late = true;
                break;
            }
        }
    }
    if late {
        d.remove(std::slice::from_ref(&container))?;
    }
    let status = child.wait()?;
    let text = tail.into_iter().collect::<Vec<_>>().join("\n").trim().to_string();
    if status.success() && !late {
        return Ok(text);
    }
    let mut said: Vec<String> = Vec::new();
    said.extend(match status.code() {
        _ if late => Some("Stopped after an hour: it didn't end by itself.".to_string()),
        Some(137) => Some("Stopped before it was done.".into()),
        _ => explain(&text).map(String::from),
    });
    said.push(text);
    said.push(mask(errors.join().unwrap_or_default().trim(), all));
    if !live {
        said.push(format!("{project} wasn't running in {env_name}, so its databases weren't there."));
    } else if !inside {
        said.push(format!("It ran apart from {}, because it wasn't written by you.", real.join(", ")));
    }
    if !held.is_empty() {
        said.push(format!("It ran without your secrets ({}), because it wasn't written by you. Edit the button and save it to make it yours.", list(held.keys())));
    }
    said.retain(|s| !s.is_empty());
    bail!("{}", said.join("\n"))
}

/// Ends the commands that `task` runs for a project.
pub fn stop_tasks(store: &Store, project: &str) -> Result<()> {
    let d = store.docker(project)?;
    let names: Vec<String> = d.containers(Some(project))?.into_iter().filter(|c| c.role == "task").map(|c| c.name).collect();
    d.remove(&names)
}

pub fn volumes(d: &Docker, prefix: &str) -> Result<Vec<String>> {
    Ok(d.run(&["volume", "ls", "-q", "--filter", &format!("name={prefix}")])?.lines().filter(|v| v.starts_with(prefix)).map(String::from).collect())
}

/// Exactly `<prefix><service>`: restore point "a" must not pick up those of "a-b".
fn of_services(d: &Docker, prefix: &str) -> Result<Vec<String>> {
    Ok(volumes(d, prefix)?.into_iter().filter(|v| services::get(&v[prefix.len()..]).is_some()).collect())
}

fn copy_volume(d: &Docker, from: &str, to: &str) -> Result<()> {
    let mounts = [format!("type=volume,source={from},target=/from,readonly"), format!("type=volume,source={to},target=/to")];
    d.run(&["run", "--rm", "--mount", &mounts[0], "--mount", &mounts[1], "--entrypoint", "sh", RELAY_IMAGE, "-c", "find /to -mindepth 1 -delete && cp -a /from/. /to/"]).map(|_| ())
}

/// Names of the restore points of every environment, by its id.
pub fn restore_points(store: &Store, project: &str) -> Result<BTreeMap<String, BTreeSet<String>>> {
    let d = &store.docker(project)?;
    let mut out: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let all = volumes(d, &format!("fg-save-{project}-"))?;
    for env in store.project(project)?.envs.values() {
        let start = format!("fg-save-{project}-{}-", env.id);
        for name in all.iter().filter_map(|v| v.strip_prefix(&start)?.rsplit_once('-')).filter(|(_, s)| services::get(s).is_some()).map(|(n, _)| n) {
            out.entry(env.id.clone()).or_default().insert(name.into());
        }
    }
    Ok(out)
}

/// Copies an environment's local data under a name.
pub fn save(store: &mut Store, project: &str, env_name: &str, name: &str) -> Result<usize> {
    let d = &store.docker(project)?;
    crate::model::check_name("restore point", name)?;
    let id = store.env(project, env_name)?.id.clone();
    let _busy = lock_named(&store.dir, project)?;
    if current(store, project).is_ok_and(|c| c == env_name) {
        clear(store, project)?;
    }
    let data = format!("fg-data-{project}-{id}-");
    let found = of_services(d, &data)?;
    for volume in &found {
        copy_volume(d, volume, &format!("fg-save-{project}-{id}-{name}-{}", &volume[data.len()..]))?;
    }
    if found.is_empty() {
        bail!("{env_name} has no local data yet");
    }
    Ok(found.len())
}

pub fn restore(store: &mut Store, project: &str, env_name: &str, name: &str) -> Result<usize> {
    let d = &store.docker(project)?;
    crate::model::check_name("restore point", name)?;
    let id = store.env(project, env_name)?.id.clone();
    let saved = format!("fg-save-{project}-{id}-{name}-");
    let found = of_services(d, &saved)?;
    if found.is_empty() {
        bail!("no restore point \"{name}\" for {env_name}");
    }
    let _busy = lock_named(&store.dir, project)?;
    if current(store, project).is_ok_and(|c| c == env_name) {
        clear(store, project)?;
    }
    for volume in &found {
        copy_volume(d, volume, &format!("fg-data-{project}-{id}-{}", &volume[saved.len()..]))?;
    }
    Ok(found.len())
}

/// Deletes an environment's local data and restore points.
pub fn delete_data(store: &Store, project: &str, env_name: &str) -> Result<()> {
    let d = &store.docker(project)?;
    let id = &store.env(project, env_name)?.id;
    for kind in ["data", "save"] {
        for volume in volumes(d, &format!("fg-{kind}-{project}-{id}-"))? {
            d.run(&["volume", "rm", &volume])?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn values(pairs: &[(&str, &str)]) -> Values {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    #[test]
    fn secrets_are_masked_and_plain_values_stay() {
        let v = values(&[("API_KEY", "abcdef123"), ("DATABASE_URL", "postgres://u:hunter22@db/x"), ("NODE_ENV", "development")]);
        assert_eq!(mask("development abcdef123 u:hunter22@db", &v), "development [API_KEY] u:[DATABASE_URL]@db");
        let v = values(&[("DB_PWD", "hunter2222"), ("SLACK_WEBHOOK_URL", "https://hooks.example/T0/B0"), ("SIGNER_PRIVATE_PEM", "-----BEGIN-----\nAAAAsecretline1\nBBBBsecretline2"), ("ACCOUNT", "f3a9c1d27b6e4a5f8c0d1e2f"), ("REGION", "us-east-2"), ("HOST", "db.example.com")]);
        assert_eq!(mask("hunter2222 https://hooks.example/T0/B0 f3a9c1d27b6e4a5f8c0d1e2f us-east-2 db.example.com", &v), "[DB_PWD] [SLACK_WEBHOOK_URL] [ACCOUNT] us-east-2 db.example.com");
        assert_eq!(mask("BBBBsecretline2", &v), "[SIGNER_PRIVATE_PEM]");
        assert!(!mask(r#"{"k":"-----BEGIN-----\nAAAAsecretline1\nBBBBsecretline2"}"#, &v).contains("secretline"));
    }

    #[test]
    fn a_tunnel_or_a_foreign_address_makes_a_service_remote() {
        let needs = vec!["postgres".to_string()];
        let mut env = Env::default();
        assert_eq!(place(&env, "postgres", &values(&[("DATABASE_URL", "postgres://u:p@localhost/x")]), &needs), Place::Local);
        assert_eq!(place(&env, "postgres", &values(&[("DATABASE_URL", "postgres://u:p@db.example.com/x")]), &needs), Place::Remote);
        env.tunnels.insert("db".into(), crate::model::Tunnel { port: 5432, target: "i-1".into(), host: "h".into(), remote_port: 5432 });
        assert_eq!(place(&env, "postgres", &values(&[]), &needs), Place::Remote);
        env.tunnels.insert("search".into(), crate::model::Tunnel { port: 4430, target: "i-1".into(), host: "h".into(), remote_port: 443 });
        let needs = vec!["opensearch".to_string()];
        assert_eq!(place(&env, "opensearch", &values(&[("OPENSEARCH_URL", "https://localhost:4430")]), &needs), Place::Remote);
        assert_eq!(place(&env, "opensearch", &values(&[("OPENSEARCH_URL", "http://localhost:9200")]), &needs), Place::Local);
    }

    #[test]
    fn migrations_never_run_against_a_remote_database() {
        let app = App { run: "npm start".into(), run_changes_database: true, needs: vec!["postgres".into()], ..Default::default() };
        let mut plan = Plan { apps: [("api".to_string(), (app, Values::new()))].into(), local: vec![], remote: vec!["postgres".into()], password: String::new(), tunnels: vec![] };
        assert!(guard(&plan).unwrap_err().to_string().contains("Nothing was started"));
        plan.remote = vec!["redis".into()];
        assert!(guard(&plan).is_ok());
        // Also when nobody noticed that the app uses a database.
        if let Some((app, values)) = plan.apps.get_mut("api") {
            app.needs.clear();
            values.insert("DIRECT_URL".into(), "postgres://u:p@db.example.com/x".into());
        }
        assert!(guard(&plan).is_err() && plan.only_local("api").is_err());
    }

    #[test]
    fn a_group_joins_what_runs_and_a_restart_keeps_to_it() {
        let app = |run: &str| App { run: run.into(), port: 3000, ..Default::default() };
        let mut p: crate::model::Project = serde_json::from_value(serde_json::json!({"root": "/nowhere", "apps": {}})).unwrap();
        p.apps = [("web".to_string(), app("npm run dev")), ("api".to_string(), app("npm run dev")), ("jobs".to_string(), app("npm run dev"))].into();
        p.now.commands = [("api".to_string(), "npm run start -- --port 4100".to_string())].into();
        let web = Options { only: vec!["web".into()], ..Default::default() };
        let joined = choose(&p, &web, true, ["api", "gone"].into_iter());
        assert_eq!(joined.only, ["web", "api"]);
        assert_eq!((joined.commands.len(), joined.ports["api"]), (1, 4100));
        assert_eq!(choose(&p, &web, false, ["api"].into_iter()).only, ["web"]);
        assert_eq!(choose(&p, &Options { restart: true, ..Default::default() }, true, ["api"].into_iter()).only, ["api"]);
        assert_eq!(choose(&p, &Options::default(), true, ["api"].into_iter()), Choice::default());
    }

    #[test]
    fn two_apps_on_one_port_are_refused() {
        let app = |port| (App { port, ..Default::default() }, Values::new());
        let plan = Plan { apps: [("a".to_string(), app(3000)), ("b".to_string(), app(3000))].into(), local: vec![], remote: vec![], password: String::new(), tunnels: vec![] };
        assert!(ports(&plan, &Env::default()).is_err());
    }
}
