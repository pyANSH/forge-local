//! Sharing a running app: with your own Tailscale devices, or through a Cloudflare link that asks for a passcode and
//! expires.

use crate::docker::{Call, Container, Docker, command};
use crate::model::Store;
use crate::run::{self, Say, current, pod_name};
use crate::vault::random;
use anyhow::{Context, Result, bail};
use std::collections::BTreeMap;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const TUNNEL_IMAGE: &str = "cloudflare/cloudflared:latest";
const GATE_IMAGE: &str = "node:24-bookworm-slim";
const GATE: &str = include_str!("gate.js");
const GATE_PAGE: &str = include_str!("gate.html");

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

struct Target {
    inside: u16,
    outside: u16,
}

fn target(store: &Store, project: &str, app: &str) -> Result<Target> {
    let status = run::status(store, project)?;
    let found = status.apps.iter().find(|a| a.app == app).with_context(|| format!("{app} isn't running in {project}"))?;
    let outside: u16 = found.address.as_deref().and_then(|a| a.rsplit(':').next()).and_then(|p| p.parse().ok()).with_context(|| format!("{app} isn't running"))?;
    let pod = store.docker(project)?.containers(Some(project))?.into_iter().find(|c| c.role == "pod").context("pod")?;
    let inside = pod.ports.split(',').filter_map(|p| p.split_once('=')).find(|(_, o)| *o == outside.to_string()).and_then(|(i, _)| i.parse().ok()).context("port")?;
    Ok(Target { inside, outside })
}

/// A passcode gets passed on, so a public link is only for environments whose data is all on this computer.
fn check_public(store: &mut Store, project: &str) -> Result<String> {
    let name = current(store, project)?;
    let env = store.env(project, &name)?;
    if env.protected {
        bail!("{name} is protected, so it can't be shared publicly");
    }
    // The settings may have changed since the start; what runs now counts as well.
    let running = store.docker(project)?.containers(Some(project))?;
    let real = run::real_with(store, project, &name, &running)?;
    if !real.is_empty() {
        bail!("{name} is connected to real systems ({}), and a public link would open them to anyone who has it and the passcode. Share an environment with local data, or share on Tailscale.", real.join(", "));
    }
    Ok(name)
}

/// Every link asks its visitors for the passcode, which comes last in the answer and is new each time.
///
/// `with`: other apps the shared one calls from the browser, such as its API. They get links too, and the shared app
/// is started again with those links in place of their localhost addresses.
pub fn public(store: &mut Store, project: &str, app: &str, with: &[String], minutes: u64, say: Say) -> Result<Vec<(String, String)>> {
    if !(1..=24 * 60).contains(&minutes) {
        bail!("a public link lasts from 1 minute to 24 hours");
    }
    let env = check_public(store, project)?;
    for wanted in with.iter().map(String::as_str).chain([app]) {
        target(store, project, wanted)?;
    }
    // It also closes the links on time.
    crate::keep::spawn(project)?;
    let passcode = format!("{:06}", u32::from_le_bytes(random()?) % 1_000_000);
    let door = Door { d: store.docker(project)?, project, env: &env, until: now() + minutes * 60, passcode };
    let result = open_all(store, &door, app, with, say);
    if result.is_err() {
        let opened: Vec<String> = with.iter().map(String::as_str).chain([app]).flat_map(|a| [door.name("share", a), door.name("gate", a)]).collect();
        door.d.remove(&opened)?;
    }
    result
}

fn open_all(store: &mut Store, door: &Door, app: &str, with: &[String], say: Say) -> Result<Vec<(String, String)>> {
    let project = door.project;
    say(&format!("opening a link for {app}"));
    let page = door.open(app, target(store, project, app)?.inside, "")?;
    let mut links = vec![(app.to_string(), page.clone())];
    let mut swaps = Vec::new();
    for other in with.iter().filter(|o| *o != app) {
        let inside = target(store, project, other)?.inside;
        say(&format!("opening a link for {other}"));
        let link = door.open(other, inside, &page)?;
        swaps.push((format!("http://localhost:{inside}"), link.clone()));
        swaps.push((format!("ws://localhost:{inside}"), link.replacen("https", "wss", 1)));
        links.push((other.clone(), link));
    }
    if !swaps.is_empty() {
        say(&format!("starting {app} again with the new addresses"));
        run::replace_app(store, project, app, &swaps)?;
    }
    links.push(("Passcode".into(), door.passcode.clone()));
    Ok(links)
}

/// What the links of one share have in common.
struct Door<'a> {
    d: Docker,
    project: &'a str,
    env: &'a str,
    until: u64,
    passcode: String,
}

impl Door<'_> {
    fn name(&self, kind: &str, app: &str) -> String {
        format!("fg-{}.{kind}.{app}", self.project)
    }

    /// The start of `docker run` for a part of this share, in the network of the project.
    fn part(&self, name: &str, app: &str) -> Vec<String> {
        let mut args: Vec<String> = ["run", "-d", "--name", name, "--network", &format!("container:{}", pod_name(self.project)), "--read-only"].map(String::from).to_vec();
        args.extend(run::limits("256m"));
        for (key, value) in [("project", self.project), ("env", self.env), ("role", "share"), ("part", app), ("until", &self.until.to_string())] {
            args.extend(["--label".into(), format!("forge.{key}={value}")]);
        }
        args
    }

    /// Cloudflare, then the gate that asks for the passcode, then the app. `called_from`: the link of the page that calls
    /// this app, or nothing.
    fn open(&self, app: &str, inside: u16, called_from: &str) -> Result<String> {
        let (tunnel, gate) = (self.name("share", app), self.name("gate", app));
        self.d.remove(&[tunnel.clone(), gate.clone()]).ok();
        let port = self.gate(&gate, app, inside, called_from)?;
        let mut args = self.part(&tunnel, app);
        args.extend([TUNNEL_IMAGE, "tunnel", "--no-autoupdate", "--url", &format!("http://127.0.0.1:{port}"), "--http-host-header", &format!("localhost:{inside}")].map(String::from));
        self.d.run(&args)?;
        let link = self.wait(&tunnel, 40, |log| link_in(log).filter(|_| log.contains("Registered tunnel connection")))?;
        link.context("Cloudflare gave no link. Try again in a minute.")
    }

    /// Gives the port it listens on, which only the project's own containers can reach.
    fn gate(&self, name: &str, app: &str, inside: u16, called_from: &str) -> Result<u16> {
        let values = [("PASSCODE", self.passcode.clone()), ("APP_PORT", inside.to_string()), ("SECONDS", self.until.saturating_sub(now()).to_string()), ("CALLED_FROM", called_from.into())];
        let values: BTreeMap<String, String> = values.map(|(k, v)| (k.to_string(), v)).into();
        let mut args = self.part(name, app);
        args.extend(["--user", "node"].map(String::from));
        args.extend(values.keys().flat_map(|k| ["-e".to_string(), k.clone()]));
        args.extend([GATE_IMAGE, "node", "-e", GATE, GATE_PAGE].map(String::from));
        self.d.call(&args, Call { env: Some(&values), ..Default::default() })?;
        let port = self.wait(name, 30, |log| log.lines().find_map(|l| l.strip_prefix("ready on ")?.trim().parse().ok()))?;
        port.with_context(|| format!("the passcode page didn't start: {}", self.d.logs(name, 20).unwrap_or_default().trim()))
    }

    fn wait<T>(&self, name: &str, seconds: u64, found: impl Fn(&str) -> Option<T>) -> Result<Option<T>> {
        let end = Instant::now() + Duration::from_secs(seconds);
        loop {
            let got = found(&self.d.logs(name, 200)?);
            if got.is_some() || Instant::now() > end {
                return Ok(got);
            }
            std::thread::sleep(Duration::from_millis(300));
        }
    }
}

fn link_in(log: &str) -> Option<String> {
    log.split_whitespace().find(|w| w.starts_with("https://") && w.ends_with(".trycloudflare.com")).map(String::from)
}

/// Runs in the keeper and with every Forge command, in case the computer slept through the end of a link.
pub fn close_expired(store: &mut Store) -> Result<()> {
    for d in store.dockers() {
        // One that isn't running has no links to close.
        let Ok(all) = d.containers(None) else { continue };
        // Tailscale remembers a share across a restart of the computer, when its port may belong to something else.
        let running = |name: &str| all.iter().any(|c| c.role == "pod" && c.running && c.project == name);
        let left: Vec<String> = store.state.projects.iter().filter(|(n, p)| Docker::named(&p.place) == d && !p.tailnet.is_empty() && !running(n)).map(|(n, _)| n.clone()).collect();
        for project in left {
            close_tailnet(store, &project).ok();
        }
        d.remove(&all.iter().filter(|c| c.role == "share" && c.until.is_none_or(|u| u <= now())).map(|c| c.name.clone()).collect::<Vec<_>>())?;
    }
    Ok(())
}

pub fn tailscale() -> Result<&'static str> {
    // In WSL, Tailscale usually runs on the Windows side.
    ["tailscale", r"C:\Program Files\Tailscale\tailscale.exe", "/mnt/c/Program Files/Tailscale/tailscale.exe", "/Applications/Tailscale.app/Contents/MacOS/Tailscale"]
        .into_iter()
        .find(|p| command(p).arg("status").output().is_ok_and(|o| o.status.success()))
        .context("Tailscale isn't running on this computer")
}

/// The same for the user's own Tailscale devices. Lasts until it is closed or the project stops.
pub fn tailnet(store: &mut Store, project: &str, app: &str, with: &[String], say: Say) -> Result<Vec<(String, String)>> {
    let name = current(store, project)?;
    if store.env(project, &name)?.protected {
        bail!("{name} is protected, so it can't be shared");
    }
    let before = store.project(project)?.tailnet.clone();
    let result = open_tailnet(store, project, app, with, say);
    if result.is_err() {
        // What this opened before it failed doesn't stay open.
        let opened = store.project(project)?.tailnet.iter().filter(|p| !before.contains(p)).copied().collect();
        close_ports(store, project, opened)?;
    }
    result
}

fn open_tailnet(store: &mut Store, project: &str, app: &str, with: &[String], say: Say) -> Result<Vec<(String, String)>> {
    let program = tailscale()?;
    let status: serde_json::Value = serde_json::from_slice(&command(program).args(["status", "--json"]).output()?.stdout)?;
    let host = status["Self"]["DNSName"].as_str().unwrap_or_default().trim_end_matches('.').to_string();
    let mut links = Vec::new();
    let mut swaps = Vec::new();
    for other in with.iter().filter(|o| *o != app) {
        let inside = target(store, project, other)?.inside;
        let link = serve(store, project, other, program, &host)?;
        swaps.push((format!("http://localhost:{inside}"), link.clone()));
        swaps.push((format!("ws://localhost:{inside}"), link.replacen("https", "wss", 1)));
        links.push((other.clone(), link));
    }
    if !swaps.is_empty() {
        say(&format!("starting {app} again with the new addresses"));
        run::replace_app(store, project, app, &swaps)?;
    }
    links.insert(0, (app.into(), serve(store, project, app, program, &host)?));
    Ok(links)
}

fn serve(store: &mut Store, project: &str, app: &str, program: &str, host: &str) -> Result<String> {
    let port = target(store, project, app)?.outside;
    // Not the app's own number, which this computer already uses, and never one that something else is shared on.
    let taken: serde_json::Value = serde_json::from_slice(&command(program).args(["serve", "status", "--json"]).output()?.stdout).unwrap_or_default();
    let open = (20443..20543u16).find(|p| taken["TCP"].get(p.to_string()).is_none()).context("no free Tailscale port")?;
    let out = command(program).args(["serve", "--bg", &format!("--https={open}"), &format!("http://127.0.0.1:{port}")]).output()?;
    if !out.status.success() {
        bail!("Tailscale refused: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    store.change(|s, _| {
        s.projects.get_mut(project).context("project")?.tailnet.push(open);
        Ok(())
    })?;
    Ok(format!("https://{host}:{open}"))
}

pub fn close_tailnet(store: &mut Store, project: &str) -> Result<()> {
    let ports = store.project(project)?.tailnet.clone();
    close_ports(store, project, ports)
}

fn close_ports(store: &mut Store, project: &str, ports: Vec<u16>) -> Result<()> {
    if ports.is_empty() {
        return Ok(());
    }
    let program = tailscale().context("this project is still shared on Tailscale, and sharing can't be switched off")?;
    for port in &ports {
        let out = command(program).args(["serve", &format!("--https={port}"), "off"]).output()?;
        let error = String::from_utf8_lossy(&out.stderr).to_string();
        if !out.status.success() && !error.contains("does not exist") {
            bail!("Tailscale didn't stop sharing port {port}: {}", error.trim());
        }
    }
    store.change(|s, _| {
        s.projects.get_mut(project).context("project")?.tailnet.retain(|p| !ports.contains(p));
        Ok(())
    })
}

pub fn close(store: &mut Store, project: &str) -> Result<()> {
    let d = store.docker(project)?;
    let open: Vec<String> = d.containers(Some(project))?.into_iter().filter(|c| c.role == "share").map(|c| c.name).collect();
    d.remove(&open)?;
    close_tailnet(store, project)
}

pub fn open_links(store: &Store, project: &str, containers: &[Container]) -> Vec<String> {
    let d = store.docker(project).unwrap_or(Docker::Here);
    let mut out: Vec<String> = containers
        .iter()
        .filter(|c| c.role == "share" && c.running && c.name.contains(".share."))
        .filter_map(|c| {
            let left = c.until?.saturating_sub(now()) / 60;
            let link = link_in(&d.logs(&c.name, 200).ok()?)?;
            // A link from before passcodes has no gate.
            let values = d.run(&["inspect", "--format", "{{range .Config.Env}}{{println .}}{{end}}", &c.name.replacen(".share.", ".gate.", 1)]).unwrap_or_default();
            let passcode = values.lines().find_map(|l| l.strip_prefix("PASSCODE=")).map_or(String::new(), |p| format!(", passcode {p}"));
            Some(format!("{}: {link} (public{passcode}, {left} min left)", c.part))
        })
        .collect();
    out.extend(store.project(project).into_iter().flat_map(|p| p.tailnet.iter().map(|p| format!("port {p}: your Tailscale devices"))));
    out
}
