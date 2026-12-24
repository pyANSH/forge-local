//! Which networks paired devices may come from: the user's Tailscale network, and the home networks they marked.

use crate::docker::command;
use crate::model::Settings;
use crate::share::tailscale;
use std::net::{IpAddr, Ipv4Addr, UdpSocket};
use std::sync::Mutex;
use std::time::{Duration, Instant};

fn on_tailscale(ip: Ipv4Addr) -> bool {
    let [a, b, ..] = ip.octets();
    a == 100 && (64..128).contains(&b)
}

/// `theirs` came in through `ours`. Gives the router of the home network that lets it in, empty for Tailscale and this
/// computer itself, or None when nothing lets it in.
pub fn way_in(settings: &Settings, theirs: IpAddr, ours: IpAddr) -> Option<String> {
    let (IpAddr::V4(theirs), IpAddr::V4(ours)) = (theirs, ours) else { return None };
    if theirs.is_loopback() || (on_tailscale(theirs) && on_tailscale(ours)) {
        return Some(String::new());
    }
    if !theirs.is_private() || !ours.is_private() {
        return None;
    }
    router().map(|r| r.id).filter(|id| settings.home.contains(id))
}

/// Whether a `way_in` from before still counts. The router isn't looked for again: a moment without it ends nothing.
pub fn still_open(settings: &Settings, way: &str) -> bool {
    way.is_empty() || settings.home.iter().any(|h| h == way)
}

#[derive(Clone)]
pub struct Router {
    /// Its hardware address: the same network name or numbers elsewhere are another network.
    pub id: String,
    pub address: String,
}

/// The router of the network this computer is on now.
pub fn router() -> Option<Router> {
    static LAST: Mutex<Option<(Instant, Option<Router>)>> = Mutex::new(None);
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, router)) = last.as_ref().filter(|(at, _)| at.elapsed() < Duration::from_secs(20)) {
        return router.clone();
    }
    let router = find_router();
    *last = Some((Instant::now(), router.clone()));
    router
}

fn text_of(program: &str, args: &[&str]) -> Option<String> {
    Some(String::from_utf8_lossy(&command(program).args(args).output().ok()?.stdout).to_string())
}

fn find_router() -> Option<Router> {
    let address = if cfg!(windows) {
        // "0.0.0.0  0.0.0.0  192.168.1.1  192.168.1.5  25": numbers only, the same in every language.
        text_of("route", &["print", "-4", "0.0.0.0"])?.lines().find_map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            (f.len() == 5 && f[0] == "0.0.0.0" && f[1] == "0.0.0.0" && f[2].parse::<Ipv4Addr>().is_ok_and(|ip| ip.is_private())).then(|| f[2].to_string())
        })?
    } else if cfg!(target_os = "macos") {
        text_of("route", &["-n", "get", "default"])?.lines().find_map(|l| l.trim().strip_prefix("gateway: ").map(String::from))?
    } else {
        std::fs::read_to_string("/proc/net/route").ok()?.lines().skip(1).find_map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            (f.get(1) == Some(&"00000000")).then(|| u32::from_str_radix(f[2], 16).ok().map(|n| Ipv4Addr::from(n.to_le_bytes()).to_string()))?
        })?
    };
    let table = if cfg!(windows) {
        text_of("arp", &["-a", &address])?
    } else if cfg!(target_os = "macos") {
        text_of("arp", &["-n", &address])?
    } else {
        std::fs::read_to_string("/proc/net/arp").ok()?
    };
    let id = table.lines().filter(|l| l.contains(&address)).flat_map(str::split_whitespace).find_map(hardware)?;
    Some(Router { id, address })
}

fn hardware(word: &str) -> Option<String> {
    let parts: Vec<u8> = word.split(['-', ':']).map(|p| u8::from_str_radix(p, 16).ok()).collect::<Option<_>>()?;
    (parts.len() == 6 && parts.iter().any(|p| *p != 0)).then(|| parts.iter().map(|p| format!("{p:02x}")).collect::<Vec<_>>().join(":"))
}

/// Where paired devices find this computer.
pub fn addresses() -> Vec<String> {
    static LAST: Mutex<Option<(Instant, Vec<String>)>> = Mutex::new(None);
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, known)) = last.as_ref().filter(|(at, _)| at.elapsed() < Duration::from_secs(60)) {
        return known.clone();
    }
    let now = find_addresses();
    *last = Some((Instant::now(), now.clone()));
    now
}

fn find_addresses() -> Vec<String> {
    let mut out = Vec::new();
    // Nothing is sent: this only asks the system which of its addresses it would use.
    if let Ok(socket) = UdpSocket::bind("0.0.0.0:0") {
        let to = router().map_or("192.0.2.1".to_string(), |r| r.address);
        if let Some(IpAddr::V4(ip)) = socket.connect((to.as_str(), 9)).and_then(|()| socket.local_addr()).ok().map(|a| a.ip())
            && ip.is_private()
            && !on_tailscale(ip)
        {
            out.push(ip.to_string());
        }
    }
    if let Some(text) = tailscale().ok().and_then(|p| text_of(p, &["ip", "-4"])) {
        out.extend(text.lines().map(str::trim).filter(|l| l.parse::<Ipv4Addr>().is_ok_and(on_tailscale)).map(String::from));
    }
    out
}

/// Why a paired computer doesn't answer at any of its addresses, as far as this device can tell.
pub fn silence(addresses: &[String]) -> String {
    // A phone can't ask its Tailscale app.
    if cfg!(any(target_os = "android", target_os = "ios")) {
        return "it can't be reached. Is Forge open there, and are both on Tailscale or on the home Wi-Fi?".into();
    }
    let theirs: Vec<&str> = addresses.iter().filter_map(|a| a.split(':').next()).filter(|a| a.parse().is_ok_and(on_tailscale)).collect();
    if theirs.is_empty() {
        return "it doesn't answer on the home network, and Tailscale wasn't on there when you paired. Switch Tailscale on there, then open it once from here at home.".into();
    }
    let Ok(program) = tailscale() else {
        return "Tailscale isn't running on this device. Open it and sign in, then try again.".into();
    };
    let status = text_of(program, &["status", "--json"]).and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    match online(&status, &theirs) {
        None => "it isn't in this device's Tailscale. Sign in to Tailscale with the same account on both.",
        Some(false) => "it is offline: switched off, asleep or without internet.",
        Some(true) => "it is online, but Forge doesn't answer there. Is Forge open on it, with device access on?",
    }
    .into()
}

/// None: Tailscale doesn't know it.
fn online(status: &serde_json::Value, addresses: &[&str]) -> Option<bool> {
    let is = |c: &serde_json::Value| c["TailscaleIPs"].as_array().is_some_and(|ips| ips.iter().any(|ip| ip.as_str().is_some_and(|ip| addresses.contains(&ip))));
    let others = status["Peer"].as_object().into_iter().flat_map(|p| p.values());
    others.chain([&status["Self"]]).find(|c| is(c)).map(|c| c["Online"].as_bool().unwrap_or(false))
}

/// Windows' own firewall keeps other devices out until a rule lets them in. This one covers Forge's port only, and
/// only for the local network and Tailscale. Windows asks the user first.
pub fn open_firewall(port: u16) -> anyhow::Result<()> {
    const RULE: &str = "Forge paired devices";
    if !cfg!(windows) || std::env::var_os("FORGE_PORT").is_some() || text_of("netsh", &["advfirewall", "firewall", "show", "rule", &format!("name={RULE}")]).is_some_and(|t| t.contains(&port.to_string())) {
        return Ok(());
    }
    let rule = format!("advfirewall firewall add rule name=\"{RULE}\" dir=in action=allow protocol=TCP localport={port} remoteip=LocalSubnet,100.64.0.0/10");
    let ask = format!("$p = Start-Process netsh -ArgumentList '{rule}' -Verb RunAs -WindowStyle Hidden -Wait -PassThru; exit $p.ExitCode");
    if !command("powershell.exe").args(["-NoProfile", "-Command", &ask]).status()?.success() {
        anyhow::bail!("Windows didn't open the firewall for paired devices. Try again and choose Yes when it asks.");
    }
    Ok(())
}

/// The program that listens at a port of this device, as far as the system tells.
pub fn who_has(port: u16) -> Option<String> {
    let name = if cfg!(windows) {
        let all = text_of("netstat", &["-ano", "-p", "TCP"])?;
        // The word for "listening" is translated; an address of zeros at the far end means the same.
        let id = all.lines().find_map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            (f.len() == 5 && f[1].ends_with(&format!(":{port}")) && f[2].ends_with(":0")).then(|| f[4].to_string())
        })?;
        let task = text_of("tasklist", &["/FI", &format!("PID eq {id}"), "/FO", "CSV", "/NH"])?;
        task.trim().split(',').next()?.trim_matches('"').trim_end_matches(".exe").to_string()
    } else {
        text_of("lsof", &["-nP", &format!("-iTCP:{port}"), "-sTCP:LISTEN", "-Fc"])?.lines().find_map(|l| l.strip_prefix('c').map(String::from))?
    };
    // These only stand in for something inside WSL or Docker, and the name would puzzle more than help.
    Some(name).filter(|n| !n.is_empty() && !["wslrelay", "docker", "com.docker", "svchost", "System", "INFO"].iter().any(|w| n.starts_with(w)))
}

/// What this computer calls itself.
pub fn own_name() -> String {
    let name = std::env::var("COMPUTERNAME").ok().or_else(|| text_of("hostname", &[])).unwrap_or_default();
    let name = name.trim().trim_end_matches(".local").to_string();
    if name.is_empty() { "computer".into() } else { name }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_tailscale_and_home_networks_get_in() {
        let ip = |t: &str| t.parse::<IpAddr>().unwrap();
        let none = Settings::default();
        let allowed = |s: &Settings, theirs, ours| way_in(s, theirs, ours).is_some_and(|way| still_open(s, &way));
        assert!(allowed(&none, ip("100.100.1.2"), ip("100.90.0.1")));
        assert!(!allowed(&none, ip("100.100.1.2"), ip("192.168.1.4")));
        assert!(!allowed(&none, ip("192.168.1.9"), ip("192.168.1.4")));
        assert!(!allowed(&none, ip("8.8.8.8"), ip("192.168.1.4")));
        if let Some(router) = router() {
            let home = Settings { home: vec![router.id.clone()], ..Default::default() };
            assert!(!still_open(&none, &router.id));
            assert!(allowed(&home, ip("192.168.1.9"), ip("192.168.1.4")));
            assert!(!allowed(&home, ip("8.8.8.8"), ip("192.168.1.4")));
        }
        assert_eq!(hardware("A0-b1-c2-0-e4-f5").as_deref(), Some("a0:b1:c2:00:e4:f5"));
        let status = serde_json::json!({"Self": {"TailscaleIPs": ["100.64.0.1"], "Online": true}, "Peer": {"k": {"TailscaleIPs": ["100.64.0.2", "fd7a::2"], "Online": false}}});
        assert_eq!([online(&status, &["100.64.0.2"]), online(&status, &["100.64.0.1"]), online(&status, &["100.64.0.3"])], [Some(false), Some(true), None]);
        assert_eq!(hardware("00:00:00:00:00:00"), None);
    }
}
