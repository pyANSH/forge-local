//! Sharing a running app: with your own Tailscale devices, or with anyone through a Cloudflare link that expires.

use crate::docker::{Container, Docker, command};
use crate::model::Store;
use crate::run::{self, Say, current, pod_name};
use anyhow::{Context, Result, bail};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const TUNNEL_IMAGE: &str = "cloudflare/cloudflared:latest";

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

/// A public link has no sign-in in front of it, so it is only for environments whose data is all on this computer.
fn check_public(store: &mut Store, project: &str) -> Result<String> {
    let name = current(store, project)?;
    let env = store.env(project, &name)?;
    if env.protected {
        bail!("{name} is protected, so it can't be shared publicly");
    }
    let mut real = run::real_systems(store, project, &name)?;
    // The settings may have changed since the start; what runs now counts as well.
    if real.is_empty() && store.docker(project)?.containers(Some(project))?.iter().any(|c| c.role == "pod" && c.real) {
        real.push("since its last start".into());
    }
    if !real.is_empty() {
        bail!("{name} is connected to real systems ({}), and a public link would open them to anyone who has it. Share an environment with local data, or share on Tailscale.", real.join(", "));
    }
    Ok(name)
}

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
    let until = now() + minutes * 60;
    let result = open_all(store, project, &env, app, with, until, say);
    if result.is_err() {
        let opened: Vec<String> = with.iter().map(String::as_str).chain([app]).map(|a| format!("fg-{project}.share.{a}")).collect();
        store.docker(project)?.remove(&opened)?;
    }
    result
}

fn open_all(store: &mut Store, project: &str, env: &str, app: &str, with: &[String], until: u64, say: Say) -> Result<Vec<(String, String)>> {
    let d = store.docker(project)?;
    let mut links = Vec::new();
    let mut swaps = Vec::new();
    for other in with.iter().filter(|o| *o != app) {
        let t = target(store, project, other)?;
        say(&format!("opening a link for {other}"));
        let link = open(&d, project, env, other, &t, until)?;
        swaps.push((format!("http://localhost:{}", t.inside), link.clone()));
        swaps.push((format!("ws://localhost:{}", t.inside), link.replacen("https", "wss", 1)));
        links.push((other.clone(), link));
    }
    if !swaps.is_empty() {
        run::replace_app(store, project, app, &swaps)?;
    }
    say(&format!("opening a link for {app}"));
    links.insert(0, (app.into(), open(&d, project, env, app, &target(store, project, app)?, until)?));
    Ok(links)
}

fn open(d: &Docker, project: &str, env: &str, app: &str, target: &Target, until: u64) -> Result<String> {
    let name = format!("fg-{project}.share.{app}");
    d.remove(&[name.clone()]).ok();
    let address = format!("http://localhost:{}", target.inside);
    let host = format!("localhost:{}", target.inside);
    let labels = [("project", project), ("env", env), ("role", "share"), ("part", app)].map(|(k, v)| format!("forge.{k}={v}"));
    let until = format!("forge.until={until}");
    d.run(&[
        "run", "-d", "--name", &name, "--network", &format!("container:{}", pod_name(project)), "--cap-drop", "ALL", "--security-opt", "no-new-privileges", "--memory", "256m",
        "--label", &labels[0], "--label", &labels[1], "--label", &labels[2], "--label", &labels[3], "--label", &until,
        TUNNEL_IMAGE, "tunnel", "--no-autoupdate", "--url", &address, "--http-host-header", &host,
    ])?;
    let end = Instant::now() + Duration::from_secs(40);
    loop {
        let log = d.logs(&name, 200)?;
        if let Some(link) = link_in(&log).filter(|_| log.contains("Registered tunnel connection")) {
            return Ok(link);
        }
        if Instant::now() > end {
            d.remove(&[name])?;
            bail!("Cloudflare gave no link. Try again in a minute.");
        }
        std::thread::sleep(Duration::from_millis(500));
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
    if ports.is_empty() {
        return Ok(());
    }
    let program = tailscale().context("this project is still shared on Tailscale, and sharing can't be switched off")?;
    for port in ports {
        let out = command(program).args(["serve", &format!("--https={port}"), "off"]).output()?;
        let error = String::from_utf8_lossy(&out.stderr).to_string();
        if !out.status.success() && !error.contains("does not exist") {
            bail!("Tailscale didn't stop sharing port {port}: {}", error.trim());
        }
    }
    store.change(|s, _| {
        s.projects.get_mut(project).context("project")?.tailnet.clear();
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
        .filter(|c| c.role == "share" && c.running)
        .filter_map(|c| {
            let left = c.until?.saturating_sub(now()) / 60;
            Some(format!("{}: {} (public, {left} min left)", c.part, link_in(&d.logs(&c.name, 200).ok()?)?))
        })
        .collect();
    out.extend(store.project(project).into_iter().flat_map(|p| p.tailnet.iter().map(|p| format!("port {p}: your Tailscale devices"))));
    out
}
