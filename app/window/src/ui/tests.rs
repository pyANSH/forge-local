//! The window with a made-up engine: what it shows, asks and does. `FORGE_SHOTS=<folder>` also draws every page there.

use super::raster::{Canvas, Tex};
use super::*;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use std::sync::Mutex;

struct Fake {
    projects: Vec<&'static str>,
    on: Vec<(String, String)>,
    asked: Vec<(String, Value)>,
    /// Bypass mode until then, in seconds since 1970.
    bypass: Option<u64>,
    /// `forge` is on the PATH.
    command: bool,
    /// What the system's own file dialog was asked for, and what a person does there, one after the other. After that they cancel.
    wanted: Vec<Want>,
    picks: Vec<Result<Option<String>, String>>,
    /// The questions of commands that wait for a person.
    waiting: Vec<Value>,
}
type Engine = Arc<Mutex<Fake>>;

fn env(name: &str, more: Value) -> Value {
    let mut env = json!({"env": name, "protected": false, "aws": null, "region": null, "tunnels": [], "variables": [], "seed": null, "points": [],
        "services": [{"service": "postgres", "place": "local", "chosen": false}, {"service": "redis", "place": "local", "chosen": false}]});
    for (k, v) in more.as_object().into_iter().flatten() {
        env[k] = v.clone();
    }
    env
}

fn engine(projects: &[&'static str], on: &[&str]) -> (Engine, Ask) {
    let fake = Arc::new(Mutex::new(Fake { projects: projects.to_vec(), on: on.iter().map(|p| (p.to_string(), "local".into())).collect(), asked: vec![], bypass: None, command: false, wanted: vec![], picks: vec![], waiting: vec![] }));
    let engine = fake.clone();
    let ask: Ask = Arc::new(move |_, op, a| {
        let mut s = fake.lock().unwrap();
        s.asked.push((op.into(), a.clone()));
        let project = a["project"].as_str().unwrap_or_default().to_string();
        let running = |s: &Fake, p: &str| s.on.iter().find(|(q, _)| q == p).map(|(_, e)| e.clone());
        let apps = |p: &str| if p == "acme" { ["acme-api", "acme-web"] } else { ["web", "api"] };
        let variables = ["API_KEY", "DATABASE_URL", "STRIPE_SECRET", "JWT_SECRET"].map(|n| json!({"app": "*", "name": n}));
        let described = apps(&project).map(|a| json!({"app": a, "run": "npm run dev", "needs": ["postgres", "redis"], "scripts": [
            {"name": "build", "text": "next build", "serves": false}, {"name": "dev", "text": "next dev", "serves": true}, {"name": "start:prod", "text": "next start", "serves": true}, {"name": "test", "text": "jest", "serves": false}, {"name": "env:push", "text": "node push.js", "serves": false, "careful": true}]}));
        let folder = |p: &str| format!(r"\\wsl.localhost\Ubuntu-20.04\home\sam\projects\work\{p}");
        Ok(match op {
            "computers" => json!({"own": "DESK", "computers": []}),
            "overview" => json!({"name": "DESK", "version": "0.1.0", "problems": [], "approvals": s.waiting, "projects": s.projects.iter().map(|p| {
                let env = running(&s, p);
                json!({"project": p, "folder": folder(p), "last_env": "local",
                    "apps": apps(p).iter().enumerate().map(|(i, a)| json!({"app": a, "up": env.is_some() && (*p != "shop" || i == 0)})).collect::<Vec<_>>(),
                    "envs": [{"env": "local", "protected": false}, {"env": "sandbox-bigco", "protected": true}],
                    "running": env.map(|e| json!({"env": e, "up": if *p == "shop" { 1 } else { 2 }, "all": 2}))})
            }).collect::<Vec<_>>()}),
            "project" => json!({"project": project, "folder": folder(&project), "apps": described, "buttons": [
                {"name": "Only the website", "about": "Enough for design work", "start": [apps(&project)[1]], "agent": true},
                {"name": "Reset demo data", "about": "", "app": apps(&project)[0], "command": "node reset.js", "agent": false},
                {"name": "Deploy", "about": "To the demo server", "app": apps(&project)[0], "command": "npm run deploy", "agent": false, "heavy": true, "risky": true}],
                "vaulted": [{"path": ".env.staging", "env": "staging"}],
                "init": [{"name": "Generate the client", "app": apps(&project)[1], "command": "npm run gen", "makes": ["src/gen"], "from": ["schema.json"], "agent": true, "due": true},
                    {"name": "Migrate", "app": apps(&project)[0], "command": "npm run migrate", "makes": [], "from": [], "risky": true, "due": false}], "envs": [
                env("local", json!({"variables": variables, "points": ["before-import"], "seed": {"app": "acme-api", "command": "npm run seed"}})),
                env("sandbox-bigco", json!({"protected": true, "aws": "bigco", "services": [{"service": "postgres", "place": "remote", "chosen": true}]})),
            ]}),
            "status" => match running(&s, &project) {
                Some(e) => json!({"environment": e, "shared": ["acme-web: https://a-b.trycloudflare.com (public, passcode 482109, 52 min left)"], "notes": [],
                    "services": ["postgres: local, localhost:50120", "redis: local, localhost:50121", "opensearch: local, localhost:50122"],
                    "apps": apps(&project).iter().enumerate().map(|(i, a)| {
                        let bad = project == "shop" && i == 1;
                        json!({"app": a, "state": if bad { "stopped" } else { "running" }, "address": format!("http://localhost:{}", 3000 + i), "problem": bad.then_some("Error: connect ECONNREFUSED 127.0.0.1:5432\nsee https://example.com/help"), "limited": (i == 0 && !bad).then_some("power saver is on")})
                    }).collect::<Vec<_>>()}),
                None => json!({"environment": "not running", "apps": [], "services": []}),
            },
            "logs" => json!((0..80).map(|i| format!("12:{i:02} {} GET /api/items/{i} 200", a["part"].as_str().unwrap_or_default())).collect::<Vec<_>>().join("\n")),
            "stop" => { s.on.retain(|(p, _)| *p != project); json!({"job": 1}) }
            "start" => {
                let env = a["env"].as_str().unwrap_or_default().to_string();
                if env == "sandbox-bigco" && a["confirm"] != "sandbox-bigco" {
                    return Err("it is protected".into());
                }
                s.on.retain(|(p, _)| *p != project);
                s.on.push((project, env));
                json!({"job": 1})
            }
            "press" => json!({"job": if a["name"] == "Only the website" { 1 } else { 4 }}),
            "usage" => json!(apps(&project).iter().enumerate().map(|(i, a)| json!({"part": a, "role": "app", "cpu": 12.3 + i as f64 * 30.0, "memory": format!("{}MiB / 2GiB", 120 + i * 300)})).chain([json!({"part": "postgres", "role": "service", "cpu": 0.4, "memory": "40MiB / 31GiB"})]).collect::<Vec<_>>()),
            "bypass" => json!({"on": s.bypass.is_some(), "until": s.bypass}),
            "bypass_set" => {
                s.bypass = a["minutes"].as_u64().map(|m| 1_900_000_000 + m * 60);
                json!({"on": s.bypass.is_some(), "until": s.bypass})
            }
            "activity" => json!([{"at": 1_899_999_000, "project": "acme", "what": "agent, in bypass mode: ran \"git push\" in acme-api, which may push, undo, delete or deploy"},
                {"at": 1_899_998_000, "project": "", "what": "bypass mode on for 4 h, by the window"}]),
            "limits" => json!({"power_saver": true, "gaming": false, "orbit_connected": false, "limits": {"cpus": 2.0, "memory": "2g", "power_saver": true, "gaming": true}, "project": null}),
            "shell_command" => json!({"program": "/usr/bin/forge", "args": ["shell", project, a["app"]], "line": format!("/usr/bin/forge shell {project} {}", a["app"].as_str().unwrap_or_default())}),
            "agents" => json!(["claude", "t3"]),
            "agent" => json!({"said": "Claude Code opens in a terminal"}),
            "share" => json!({"job": 2}),
            "look_in" => json!({"job": 6}),
            "clean_look" => json!({"job": 7}),
            "clean" => json!({"job": 8}),
            "import" if a["path"] == "/home/sam/projects/two" => json!({"job": 3}),
            "add" | "import" => return if a["apps"].is_null() { Err("apps found: one, two, three. Choose with --apps".into()) } else { Ok(json!({"job": 3})) },
            "job" => match a["id"].as_u64() {
                Some(2) => json!({"lines": [], "result": [{"app": "web", "link": "https://a-b.trycloudflare.com"}, {"app": "Passcode", "link": "482109"}]}),
                Some(6) => json!({"lines": [], "result": {"path": "/home/sam/projects", "found": [
                    {"name": "one", "path": "/home/sam/projects/one", "apps": ["web", "api"], "env_files": ["web/.env", "web/.env.production"], "known": null},
                    {"name": "two", "path": "/home/sam/projects/two", "apps": ["site"], "env_files": [], "known": null},
                    {"name": "acme", "path": "/home/sam/projects/acme", "apps": ["acme-api"], "env_files": [], "known": "acme"}]}}),
                Some(7) => json!({"lines": [], "result": [
                    {"id": "folder:acme:web/node_modules", "project": "acme", "name": "web/node_modules", "about": "installed packages", "bytes": 734003200, "usual": true},
                    {"id": "folder:acme:web/dist", "project": "acme", "name": "web/dist", "about": "has .env in it, so look first", "bytes": 5242880, "usual": false}]}),
                Some(8) => json!({"lines": [], "result": {"freed": "705 MB", "kept": ["shop is running. Stop it first."]}}),
                Some(4) => json!({"lines": ["resetting"], "result": "12 rows are back"}),
                Some(5) => json!({"lines": ["compiling"], "error": "Type error: x is not a number"}),
                Some(3) => { s.projects.push("fresh"); json!({"lines": [], "result": {"project": "fresh"}}) }
                _ => json!({"lines": ["local services: postgres, redis"], "result": true}),
            },
            "folders" => match a["path"].as_str().unwrap_or_default() {
                "" => json!({"path": "", "folders": ["/home/sam"]}),
                path => json!({"path": path, "parent": "/home", "folders": [format!("{path}/projects"), format!("{path}/music")]}),
            },
            "offer" => json!({"text": "forge:code", "rows": (0..33).map(|y| (0..33).map(|x| if (x * y + x) % 3 == 0 { '1' } else { '0' }).collect::<String>()).collect::<Vec<_>>()}),
            "devices" => json!({"on": true, "addresses": ["100.92.1.4", "192.168.1.45"], "home": true, "router": "192.168.1.1", "devices": [{"key": "p", "name": "Pixel 9", "seen": 1797926400}]}),
            "settings" => json!({"windows": true, "run_in": "", "distributions": ["Ubuntu-20.04"], "key_place": "Windows Credential Manager"}),
            "older" => json!([]),
            "approvals" => json!(s.waiting),
            "approve" => {
                let Some(at) = s.waiting.iter().position(|q| q["id"] == a["id"]) else { return Err("nobody waits for this answer any more: the command has ended".into()) };
                if let Some(word) = s.waiting[at]["typed"].as_str().filter(|w| a["yes"] == true && a["typed"] != *w) {
                    return Err(format!("type {word} to confirm"));
                }
                s.waiting.remove(at);
                json!(true)
            }
            "command" => match a["on"].as_bool() {
                Some(on) => { s.command = on; Value::Null }
                None if s.command => json!({"works": true, "title": "\"forge\" works in a terminal", "about": "/home/sam/.local/bin/forge  →  /opt/forge/forge", "can": "remove"}),
                None => json!({"works": false, "title": "\"forge\" doesn't work in a terminal yet", "about": "Adds /home/sam/.local/bin/forge, for you only.", "can": "add"}),
            },
            "env_import_look" => json!({"new": ["NEW_ONE"], "same": ["DATABASE_URL"], "conflicts": ["API_KEY", "JWT_SECRET"]}),
            "env_import" => json!("1 values saved, 1 kept as they were"),
            "env_export" if a["env"] == "sandbox-bigco" && a["confirm"] != "sandbox-bigco" => return Err("type sandbox-bigco to confirm".into()),
            "env_export" => json!({"text": "API_KEY=s3cret-value\n", "count": 4}),
            "save_file" if a["path"].as_str().is_some_and(|p| p.ends_with("taken.env")) && a["replace"] != true => json!({"exists": true}),
            "save_file" => json!({"saved": a["path"]}),
            "env_vault_look" => json!({"files": [{"path": ".env", "env": "local", "apps": ["*"], "new_env": false, "before": true}, {"path": "api/.env.staging", "env": "staging", "apps": ["acme-api"], "new_env": true, "before": false}],
                "tracked": [], "new": 3, "same": 1, "conflicts": [{"id": "local/*/API_KEY", "env": "local", "app": "*", "name": "API_KEY"}, {"id": "staging/acme-api/JWT_SECRET", "env": "staging", "app": "acme-api", "name": "JWT_SECRET"}], "refused": []}),
            "env_vault" => json!([".env is in the vault: local", "api/.env.staging is in the vault: staging", "3 values saved, 1 the same already"]),
            "env_revert_look" if project == "shop" => json!([{"path": ".env", "env": "live", "protected": true, "there": false, "same": false}, {"path": ".env.main", "env": "main", "protected": true, "there": false, "same": false}]),
            "env_revert_look" => json!([{"path": ".env.staging", "env": "staging", "protected": s.projects.len() > 1, "there": true, "same": false}]),
            "env_revert" => json!([".env.staging is back"]),
            _ => json!(true),
        })
    });
    (engine, ask)
}

/// The system's own file dialog, with a made-up person in front of it.
fn chooser(engine: &Engine) -> Choose {
    let fake = engine.clone();
    Arc::new(move |want| {
        let mut s = fake.lock().unwrap();
        s.wanted.push(want);
        if s.picks.is_empty() { Ok(None) } else { s.picks.remove(0) }
    })
}

const MANY: [&str; 7] = ["acme", "billing", "docs-site", "notes", "photos", "shop", "tasks"];

struct Hand {
    h: Harness<'static, App>,
    engine: Engine,
}
impl Hand {
    fn new(projects: &[&'static str], on: &[&str]) -> Hand {
        motion::set_level(motion::Level::Off);
        let (engine, ask) = engine(projects, on);
        let choose = chooser(&engine);
        let h = Harness::builder().with_size(vec2(1180.0, 1600.0)).build_eframe(move |cc| {
            apply(&cc.egui_ctx);
            App::new(&cc.egui_ctx, ask, choose)
        });
        let mut hand = Hand { h, engine };
        hand.rest();
        hand
    }
    fn rest(&mut self) {
        for _ in 0..12 {
            self.h.step();
            std::thread::sleep(Duration::from_millis(15));
        }
    }
    fn click(&mut self, label: &str) {
        self.nth(label, 0);
    }
    /// The nth of what is pressed by this name.
    fn nth(&mut self, label: &str, n: usize) {
        self.h.get_all_by(|node| node.label().as_deref() == Some(label) && node.role() != Role::Label).nth(n).unwrap_or_else(|| panic!("nothing to press is called {label}")).click();
        self.rest();
    }
    fn sees(&self, words: &str) -> bool {
        self.h.query_all_by(|node| node.label().is_some_and(|l| l.contains(words)) || node.value().is_some_and(|v| v.contains(words))).next().is_some()
    }
    fn write(&mut self, field: &str, words: &str) {
        let find = |node: &egui_kittest::kittest::AccessKitNode| node.label().as_deref() == Some(field) && matches!(node.role(), Role::TextInput | Role::MultilineTextInput | Role::PasswordInput);
        self.h.get_by(find).focus();
        self.h.step();
        self.h.get_by(find).type_text(words);
        self.rest();
    }
    /// Writes over what is in a field.
    fn replace(&mut self, field: &str, words: &str) {
        let find = |node: &egui_kittest::kittest::AccessKitNode| node.label().as_deref() == Some(field) && node.role() == Role::TextInput;
        self.h.get_by(find).focus();
        self.h.step();
        self.h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        self.h.get_by(find).type_text(words);
        self.rest();
    }
    fn key(&mut self, key: egui::Key) {
        self.h.key_press(key);
        self.rest();
    }
    /// What the person does in the next file dialog.
    fn will_pick(&self, end: Result<Option<&str>, &str>) {
        self.engine.lock().unwrap().picks.push(end.map(|p| p.map(String::from)).map_err(String::from));
    }
    fn wanted(&self) -> Vec<Want> {
        std::mem::take(&mut self.engine.lock().unwrap().wanted)
    }
    /// How often something was asked.
    fn times(&self, op: &str) -> usize {
        self.engine.lock().unwrap().asked.iter().filter(|(o, _)| o == op).count()
    }
    /// These questions wait now, and the other half of Forge says so.
    fn ask(&mut self, waiting: &[Value]) {
        self.engine.lock().unwrap().waiting = waiting.to_vec();
        self.h.state().link.asked(json!(waiting));
        // The first time it is only measured.
        self.h.step();
        self.h.step();
    }
    /// Until a question can be allowed.
    fn read_it(&mut self) {
        std::thread::sleep(Duration::from_millis(420));
        self.rest();
    }
    fn can_allow(&self) -> bool {
        !self.h.get_by(|n| n.label().as_deref() == Some("Allow") && n.role() == Role::Button).accesskit_node().is_disabled()
    }
    fn asked(&self, op: &str) -> Option<Value> {
        self.engine.lock().unwrap().asked.iter().rev().find(|(o, _)| o == op).map(|(_, a)| a.clone())
    }
}

#[test]
fn projects_can_be_found_started_and_stopped() {
    let mut w = Hand::new(&MANY, &["acme"]);
    assert!(w.sees("billing, stopped") && w.sees("acme, running"));
    w.write("Search projects", "do");
    assert!(w.sees("docs-site") && !w.sees("billing"));
    w.key(egui::Key::Escape);
    assert!(w.sees("billing"));
    w.click("Running");
    assert!(!w.sees("billing"));
    w.click("All");
    // The second project is the first one that is stopped.
    w.click("Start local");
    assert_eq!(w.asked("start").unwrap()["project"], "billing");
    assert!(w.sees("Restart") && w.h.state().at.project == "billing");
    w.click("Stop");
    assert!(w.engine.lock().unwrap().on.iter().all(|(p, _)| p != "billing"));
    assert!(w.sees("Start local") && !w.sees("Stopping"));
    w.click("‹  Projects");
    w.click("Open");
    // The website, not the API that is listed before it.
    assert_eq!(w.asked("open_page").unwrap()["url"], "http://localhost:3001");
}

#[test]
fn a_protected_environment_needs_its_name() {
    let mut w = Hand::new(&["acme"], &["acme"]);
    w.click("acme, running");
    w.click("sandbox-bigco");
    w.click("Switch to sandbox-bigco");
    assert!(w.asked("start").is_none());
    w.write("Type sandbox-bigco to confirm", "sandbox");
    w.click("Start");
    assert!(w.asked("start").is_none(), "a wrong name must not start it");
    w.write("Type sandbox-bigco to confirm", "-bigco");
    w.key(egui::Key::Enter);
    assert_eq!(w.asked("start").unwrap()["confirm"], "sandbox-bigco");
    assert_eq!(w.engine.lock().unwrap().on[0].1, "sandbox-bigco");
}

#[test]
fn buttons_and_scripts_take_one_press() {
    let mut w = Hand::new(&["acme"], &["acme"]);
    w.click("acme, running");
    assert!(w.sees("Enough for design work · Starts acme-web") && w.sees("Scripts of acme-api"));
    // Of the buttons, "Run" is only on the one with a command.
    w.click("Run");
    assert_eq!(w.asked("press").unwrap(), json!({"project": "acme", "env": "local", "name": "Reset demo data", "confirm": null}));
    assert!(w.sees("12 rows are back"));
    w.click("OK");
    w.click("Start");
    assert_eq!(w.asked("press").unwrap()["name"], "Only the website");
    w.click("start:prod");
    assert_eq!(w.asked("press").unwrap(), json!({"project": "acme", "env": "local", "app": "acme-api", "script": "start:prod", "confirm": null}));
    w.click("OK");

    w.click("env:push");
    assert!(w.sees("node push.js") && w.asked("press").unwrap()["script"] == "start:prod", "it asks first");
    w.click("Cancel");
    w.click("env:push");
    w.click("Run it");
    assert_eq!(w.asked("press").unwrap()["script"], "env:push");
    w.click("OK");

    w.nth("Edit", 1);
    w.write("Name", "!");
    w.click("Save");
    let saved = w.asked("button_set").unwrap();
    assert_eq!((&saved["instead_of"], &saved["button"]["command"]), (&json!("Reset demo data"), &json!("node reset.js")));
    assert!(saved["name"].as_str().unwrap().contains('!'));
    w.click("New start button");
    w.write("Name", "All");
    w.write("Command for acme-web, when it isn't npm run dev", "npm run start:prod");
    w.click("Save");
    assert_eq!(w.asked("button_set").unwrap()["button"], json!({"about": "", "start": ["acme-api", "acme-web"], "commands": {"acme-web": "npm run start:prod"}, "heavy": false, "risky": false}));
}

#[test]
fn risky_buttons_ask_first_and_heavy_ones_can_run_limited() {
    let mut w = Hand::new(&["acme"], &["acme"]);
    w.click("acme, running");
    assert!(w.sees("Deploy, To the demo server · npm run deploy in acme-api, Heavy, Risky"));
    w.nth("Run", 1);
    assert!(w.sees("Run Deploy?") && w.asked("press").is_none(), "nothing runs before the yes");
    w.click("Cancel");
    assert!(w.asked("press").is_none());
    w.nth("Run", 1);
    w.click("Run it");
    assert_eq!(w.asked("press").unwrap(), json!({"project": "acme", "env": "local", "name": "Deploy", "confirm": null, "confirm_risky": true}));
    w.click("OK");
    w.click("Run limited");
    w.click("Run it");
    let pressed = w.asked("press").unwrap();
    assert_eq!((&pressed["limited"], &pressed["confirm_risky"]), (&json!(true), &json!(true)));
    w.click("OK");
    // Its edit dialog says so too, and keeps it.
    w.nth("Edit", 2);
    w.click("Save");
    let saved = w.asked("button_set").unwrap();
    assert_eq!((&saved["button"]["heavy"], &saved["button"]["risky"]), (&json!(true), &json!(true)));
    w.nth("Edit", 1);
    w.click("Heavy: it works the computer hard, like a build. Limited while the computer saves power or a game runs");
    w.click("Save");
    assert_eq!(w.asked("button_set").unwrap()["button"]["heavy"], true);
}

#[test]
fn only_the_risky_steps_of_what_starts_are_asked_about() {
    // "Migrate" is a step of acme-api. Once both apps run, once none.
    for (running, name) in [(&["acme"][..], "acme, running"), (&[][..], "acme, stopped")] {
        let mut w = Hand::new(&["acme"], running);
        w.click(name);
        let app = w.h.state();
        let mut now = (**app.link.get().detail.as_ref().unwrap()).clone();
        now.0.init.as_mut().unwrap()[1].due = true;
        app.link.get().detail = Some(Arc::new(now));
        let asks = |op: &str, args: Value| !app.risky("acme", op, &args).is_empty();
        assert!(asks("start", json!({"env": "local"})) && asks("start", json!({"env": "local", "only": ["acme-api"]})) && asks("init", json!({"env": "local"})));
        // A restart keeps to what runs, and an app joins what runs in the same environment.
        assert!(asks("start", json!({"env": "local", "restart": true})));
        assert_eq!(asks("start", json!({"env": "local", "only": ["acme-web"]})), !running.is_empty());
        assert_eq!(asks("press", json!({"env": "local", "name": "Only the website"})), !running.is_empty());
        assert!(!asks("start", json!({"env": "sandbox-bigco", "only": ["acme-web"]})));
        assert!(!asks("press", json!({"env": "sandbox-bigco", "app": "acme-web", "script": "dev"})) && asks("press", json!({"env": "sandbox-bigco", "app": "acme-api", "script": "dev"})));
    }
}

#[test]
fn an_app_gets_a_shell() {
    let mut w = Hand::new(&["acme"], &["acme"]);
    w.click("acme, running");
    w.click("Shell");
    assert!(w.sees("Shell in acme-api"));
    w.click("Open a terminal");
    assert_eq!(w.asked("shell_command").unwrap(), json!({"project": "acme", "app": "acme-api", "env": "local", "secrets": false, "limited": false}));
    assert_eq!(w.asked("terminal").unwrap(), json!({"program": "/usr/bin/forge", "args": ["shell", "acme", "acme-api"]}));
    // Secrets need the environment's name, which the command in the terminal asks for: this dialog doesn't ask too.
    w.nth("Shell", 1);
    w.click("With its secrets: Forge asks for the environment's name");
    w.click("Open a terminal");
    assert!(!w.sees("Type local to confirm"));
    let asked = w.asked("shell_command").unwrap();
    assert_eq!((&asked["app"], &asked["secrets"]), (&json!("acme-web"), &json!(true)));
}

#[test]
fn usage_and_limits_are_shown() {
    let mut w = Hand::new(&["acme"], &["acme"]);
    w.click("acme, running");
    for _ in 0..10 {
        w.rest();
    }
    assert!(w.sees("acme, Running, Limited: power saver is on"));
    assert!(w.sees("acme-api, localhost:3000 · npm run dev · limited: power saver is on, running, 12% CPU · 120 MiB, Limited"));
    assert!(w.sees("acme-web, localhost:3001 · npm run dev, running, 42% CPU · 420 MiB") && !w.sees("postgres, 0%"));
    assert_eq!(w.asked("usage").unwrap(), json!({"project": "acme"}));
}

#[test]
fn limits_are_set() {
    let mut w = Hand::new(&["acme"], &["acme"]);
    w.click("Settings");
    for _ in 0..10 {
        w.rest();
    }
    assert!(w.sees("Limited now: power saver is on.") && w.sees("Orbit: not connected"));
    w.click("Change");
    w.replace("CPUs, for example 2 or 1.5", "4");
    w.replace("Memory, for example 2g or 512m", "6g");
    w.click("Save");
    assert_eq!(w.asked("limits_set").unwrap(), json!({"limits": {"cpus": 4.0, "memory": "6g", "power_saver": true, "gaming": true}}));
    w.click("When Orbit gaming mode is on");
    assert_eq!(w.asked("limits_set").unwrap()["limits"]["gaming"], false);
    w.click("Connect");
    assert!(w.asked("orbit_connect").is_some());

    // A project can have its own.
    w.click("Projects");
    w.click("acme, running");
    w.click("About");
    for _ in 0..10 {
        w.rest();
    }
    assert!(w.sees("2 CPUs and 2g of memory, As in the settings."));
    w.click("Change");
    w.replace("Memory, for example 2g or 512m", "4g");
    w.click("Save");
    assert_eq!(w.asked("project_limits_set").unwrap(), json!({"project": "acme", "limits": {"cpus": 2.0, "memory": "4g"}}));
}

#[test]
fn an_agent_gets_what_went_wrong() {
    let mut w = Hand::new(&["shop"], &["shop"]);
    w.click("shop, crashed");
    w.click("Let an agent fix it");
    w.write("Anything it should know (optional)", "it worked yesterday");
    w.click("Go");
    let sent = w.asked("agent").unwrap();
    assert_eq!((&sent["with"], &sent["env"], &sent["note"]), (&json!("claude"), &json!("local"), &json!("it worked yesterday")));
    assert!(sent["error"].as_str().unwrap().starts_with("api stopped with an error:\nError: connect ECONNREFUSED"));
    w.click("Let an agent set them up");
    w.click("Go");
    assert!(w.asked("agent").unwrap()["error"].is_null());
}

#[test]
fn variables_are_set_and_never_shown() {
    let mut w = Hand::new(&["acme"], &["acme"]);
    w.click("acme, running");
    w.click("Variables");
    assert!(w.sees("JWT_SECRET"));
    w.click("Add one");
    w.write("Name", "TOKEN");
    w.write("Value", " s3cret ");
    assert!(!w.sees("s3cret"));
    w.click("Save");
    assert_eq!(w.asked("env_set").unwrap(), json!({"project": "acme", "env": "local", "name": "TOKEN", "app": "*", "value": " s3cret "}));
    w.click("API_KEY");
    w.click("Delete this variable");
    assert_eq!(w.asked("env_unset").unwrap(), json!({"project": "acme", "env": "local", "name": "API_KEY", "app": "*"}));
    w.click("Delete");
    w.key(egui::Key::Escape);
    assert!(w.asked("env_remove").is_none() && w.h.state().at.env.is_some());
    w.key(egui::Key::Escape);
    assert!(w.h.state().at.env.is_none());
}

#[test]
fn values_that_differ_are_asked_about_before_an_import() {
    let mut w = Hand::new(&["acme"], &["acme"]);
    w.click("acme, running");
    w.click("Variables");
    w.click("Import");
    w.write("Content", "API_KEY=new\nJWT_SECRET=new\nNEW_ONE=1");
    w.click("Next");
    assert_eq!(w.asked("env_import_look").unwrap()["text"], "API_KEY=new\nJWT_SECRET=new\nNEW_ONE=1");
    assert!(w.asked("env_import").is_none(), "nothing is saved before the question");
    assert!(w.sees("Replace API_KEY") && w.sees("Replace JWT_SECRET") && w.sees("1 new"));
    w.click("Replace all");
    w.click("Replace JWT_SECRET");
    w.click("Save");
    assert_eq!(w.asked("env_import").unwrap(), json!({"project": "acme", "env": "local", "app": "*", "text": "API_KEY=new\nJWT_SECRET=new\nNEW_ONE=1", "replace": ["API_KEY"]}));
    assert!(w.sees("1 kept as they were"));
    w.click("Import");
    w.write("Content", "API_KEY=new");
    w.click("Next");
    w.click("Replace all");
    w.click("Keep all");
    w.click("Save");
    assert_eq!(w.asked("env_import").unwrap()["replace"], json!([]));
}

#[test]
fn values_are_exported_to_a_file_without_being_shown() {
    let mut w = Hand::new(&["acme"], &["acme"]);
    w.click("acme, running");
    w.click("Variables");
    w.click("Export");
    w.click("Next");
    assert_eq!(w.asked("env_export").unwrap(), json!({"project": "acme", "env": "local", "app": "*", "confirm": null}));
    assert!(w.sees("4 values of local") && !w.sees("s3cret-value"));
    w.replace("File", "/home/sam/taken.env");
    w.click("Save");
    assert_eq!(w.asked("save_file").unwrap(), json!({"path": "/home/sam/taken.env", "text": "API_KEY=s3cret-value\n", "replace": false}));
    assert!(w.sees("Replace /home/sam/taken.env?"));
    w.click("Replace");
    assert_eq!(w.asked("save_file").unwrap()["replace"], true);
    assert!(w.sees("Saved /home/sam/taken.env"));

    // A protected environment's values need its name.
    w.h.state_mut().at.env = Some("sandbox-bigco".into());
    w.rest();
    w.click("Export");
    w.click("Next");
    assert_eq!(w.asked("env_export").unwrap()["env"], "local", "not before the name is typed");
    w.write("sandbox-bigco is protected. Type sandbox-bigco to confirm", "sandbox-bigco");
    w.click("Next");
    assert_eq!(w.asked("env_export").unwrap()["confirm"], "sandbox-bigco");
}

/// A window with the values of an environment made, and a place for them to be chosen.
fn exporting() -> (Hand, String) {
    let mut w = Hand::new(&["acme"], &["acme"]);
    w.click("acme, running");
    w.click("Variables");
    w.click("Export");
    w.click("Next");
    let place = w.h.get_by(|n| n.label().as_deref() == Some("File") && n.role() == Role::TextInput).value().unwrap();
    assert!(place.ends_with("acme-local.env") && std::path::Path::new(&place).is_absolute(), "{place}");
    (w, place)
}

#[test]
fn the_system_asks_where_to_save() {
    let (mut w, place) = exporting();
    // Whoever cancels there is back here, with nothing written.
    w.click("Save");
    assert_eq!(w.wanted(), [Want::Save(place.clone().into())]);
    assert!(w.sees("4 values of local") && w.asked("save_file").is_none());
    // It asked about the file that is there already, so nobody asks again.
    w.will_pick(Ok(Some("/home/sam/taken.env")));
    w.click("Save");
    assert_eq!(w.wanted(), [Want::Save(place.into())]);
    assert_eq!(w.asked("save_file").unwrap(), json!({"path": "/home/sam/taken.env", "text": "API_KEY=s3cret-value\n", "replace": true}));
    assert!(w.sees("Saved /home/sam/taken.env") && !w.sees("Replace") && w.h.state().dialog.is_none());
    assert_eq!(w.times("save_file"), 1);
}

#[test]
fn a_chosen_place_fills_the_path_in() {
    let (mut w, place) = exporting();
    w.will_pick(Ok(Some("/home/sam/taken.env")));
    w.click("Choose...");
    assert_eq!(w.wanted(), [Want::Save(place.into())]);
    assert!(w.sees("/home/sam/taken.env") && w.asked("save_file").is_none());
    w.click("Save");
    assert_eq!(w.asked("save_file").unwrap()["replace"], true);
    assert!(w.wanted().is_empty() && w.sees("Saved /home/sam/taken.env"));

    // A path that was changed after that was never asked about.
    w.click("Export");
    w.click("Next");
    w.will_pick(Ok(Some("/home/sam/one.env")));
    w.click("Choose...");
    w.replace("File", "/home/sam/taken.env");
    w.click("Save");
    assert_eq!(w.asked("save_file").unwrap()["replace"], false);
    assert!(w.sees("Replace /home/sam/taken.env?"));
}

#[test]
fn without_a_file_dialog_a_path_is_typed() {
    let (mut w, place) = exporting();
    w.will_pick(Err("This computer has no file dialog"));
    w.click("Save");
    assert!(w.sees("This computer has no file dialog. Type the whole path instead.") && w.sees("4 values of local"));
    assert!(w.asked("save_file").is_none());
    w.click("Save");
    assert_eq!(w.asked("save_file").unwrap(), json!({"path": place, "text": "API_KEY=s3cret-value\n", "replace": false}));
    assert_eq!(w.wanted().len(), 1, "it isn't tried again and again");
}

#[test]
fn the_window_goes_on_while_the_file_dialog_is_open() {
    let (mut w, _) = exporting();
    let (end, open) = mpsc::channel::<Option<String>>();
    let open = Mutex::new(open);
    w.h.state_mut().link.choose = Arc::new(move |_| Ok(open.lock().unwrap().recv().unwrap()));
    w.click("Save");
    w.click("Save");
    assert!(w.sees("The file dialog is opening, or open behind this window"));
    // Its answer is about a dialog that is closed by now: nothing is written.
    w.click("Cancel");
    end.send(Some("/home/sam/late.env".into())).unwrap();
    w.rest();
    assert!(w.asked("save_file").is_none() && !w.h.state().choosing);
    w.click("Export");
    w.click("Next");
    w.click("Save");
    end.send(Some("/home/sam/now.env".into())).unwrap();
    w.rest();
    assert_eq!(w.asked("save_file").unwrap()["path"], "/home/sam/now.env");
}

#[test]
fn a_file_can_be_chosen_for_an_import() {
    let mut w = Hand::new(&["acme"], &["acme"]);
    let file = std::env::temp_dir().join(format!("forge-window-{}.env", std::process::id()));
    std::fs::write(&file, "API_KEY=new\n").unwrap();
    w.click("acme, running");
    w.click("Variables");
    w.click("Import");
    w.will_pick(Ok(Some("/nowhere/.env")));
    w.click("Choose a file...");
    assert_eq!(w.wanted(), [Want::Open(r"\\wsl.localhost\Ubuntu-20.04\home\sam\projects\work\acme".into())]);
    assert!(w.sees("/nowhere/.env: ") && w.sees("Import a .env file"));
    w.will_pick(Err("This computer has no file dialog"));
    w.click("Choose a file...");
    assert!(w.sees("This computer has no file dialog. Paste the text instead."));
    w.will_pick(Ok(Some(file.to_str().unwrap())));
    w.click("Choose a file...");
    w.click("Next");
    assert_eq!(w.asked("env_import_look").unwrap()["text"], "API_KEY=new\n");
    std::fs::remove_file(file).unwrap();
}

#[test]
fn the_command_is_added_and_removed() {
    let mut w = Hand::new(&["acme"], &[]);
    w.click("Settings");
    assert!(w.sees("\"forge\" doesn't work in a terminal yet, Adds /home/sam/.local/bin/forge, for you only."));
    assert!(w.asked("command").unwrap()["on"].is_null(), "only a person adds it");
    w.click("Add to PATH");
    assert!(w.sees("\"forge\" works in a terminal, /home/sam/.local/bin/forge  →  /opt/forge/forge") && w.sees("Added. Open a new terminal to use it."));
    w.click("Remove");
    assert!(w.sees("doesn't work in a terminal yet") && !w.engine.lock().unwrap().command);
}

#[test]
fn env_files_move_into_the_vault_and_back() {
    let mut w = Hand::new(&["acme"], &["acme"]);
    w.click("acme, running");
    w.click("Variables");
    assert!(w.sees("In the vault: .env.staging (staging)"));
    w.click("Move .env files into the vault");
    assert!(w.sees(".env  →  local, every app, in place of the one moved before, which is then gone") && w.sees("api/.env.staging  →  staging (new), acme-api") && w.sees("2 with another value"));
    w.click("Next");
    assert!(w.asked("env_vault").is_none());
    assert!(w.sees("Replace API_KEY in local") && w.sees("Replace JWT_SECRET in staging, acme-api"));
    w.click("Replace JWT_SECRET in staging, acme-api");
    w.click("Move");
    assert_eq!(w.asked("env_vault").unwrap(), json!({"project": "acme", "replace": ["staging/acme-api/JWT_SECRET"]}));
    assert!(w.sees("api/.env.staging is in the vault: staging"));
    w.click("OK");
    w.click("Put files back");
    assert!(w.sees("a file with other content is there now"));
    w.click("Replace the files that are there now");
    w.click("Put back");
    assert_eq!(w.asked("env_revert").unwrap(), json!({"project": "acme", "current": false, "force": true, "confirm": null}));
    assert!(w.sees(".env.staging is back"));
    w.click("About");
    w.click("Remove");
    assert!(w.sees("only in Forge and are deleted with it: .env.staging"));
}

#[test]
fn files_of_a_protected_environment_come_back_after_its_name() {
    for (project, word) in [("acme", "staging"), ("shop", "shop")] {
        let mut w = Hand::new(&["acme", "shop"], &["acme", "shop"]);
        w.h.state_mut().open_project(project);
        w.rest();
        w.click("Variables");
        w.click("Put files back");
        w.click("Put back");
        assert!(w.asked("env_revert").is_none(), "not before the name is typed");
        w.write(&format!("Type {word} to confirm"), word);
        w.click("Put back");
        assert_eq!(w.asked("env_revert").unwrap()["confirm"], word);
    }
}

#[test]
fn logs_begin_at_the_newest_line() {
    let mut w = Hand::new(&["acme"], &["acme"]);
    w.click("acme, running");
    w.click("Logs");
    assert!(w.sees("acme-api GET /api/items/79"));
    w.click("redis");
    assert_eq!(w.asked("logs").unwrap(), json!({"project": "acme", "part": "redis", "errors": false}));
    w.click("Only errors");
    assert_eq!(w.asked("logs").unwrap()["errors"], true);
}

#[test]
fn projects_are_found_in_a_folder() {
    let mut w = Hand::new(&[], &[]);
    w.click("Choose a folder");
    w.click("/home/sam");
    w.click("projects");
    w.click("Use this folder");
    assert!(w.sees("2 projects are in there") && !w.sees("acme"));
    w.click("one  (web, api)");
    w.click("Add");
    // It has many apps, so that is asked next.
    assert_eq!(w.asked("import").unwrap()["env_files"], true);
    assert!(w.sees("Which apps of one?"));
    w.click("two");
    w.click("Add");
    assert_eq!(w.asked("import").unwrap(), json!({"project": "", "path": "/home/sam/projects/one", "apps": ["two"], "env_files": true}));
    assert_eq!(w.h.state().at.project, "fresh");
}

#[test]
fn a_git_address_is_cloned() {
    let mut w = Hand::new(&[], &[]);
    w.click("Choose a folder");
    w.write("Folder, or a git address to clone", "git@github.com:sam/shop.git");
    w.click("Go there");
    assert_eq!(w.asked("look_in").unwrap(), json!({"project": "", "address": "git@github.com:sam/shop.git"}));
}

#[test]
fn cleaning_up_asks_twice_for_what_does_not_come_back() {
    let mut w = Hand::new(&["acme"], &[]);
    w.click("Clean up");
    assert!(w.sees("700 MB can be freed"));
    w.click("Delete");
    assert_eq!(w.asked("clean").unwrap()["ids"], json!(["folder:acme:web/node_modules"]));
    assert!(w.sees("705 MB freed") && w.sees("shop is running. Stop it first."));
    w.click("Clean up");
    w.click("5 MB  acme: web/dist  (has .env in it, so look first)");
    w.click("Delete");
    assert!(w.sees("Some of it can't be made again"));
    w.write("Type delete to confirm", "delete");
    w.click("Delete for good");
    let asked = w.asked("clean").unwrap();
    assert_eq!((asked["ids"].as_array().unwrap().len(), &asked["confirm"]), (2, &json!("delete")));
}

#[test]
fn set_up_steps_are_seen_and_changed() {
    let mut w = Hand::new(&["acme"], &[]);
    w.click("acme, stopped");
    w.click("About");
    assert!(w.sees("After a fresh clone") && w.sees("Runs at the next start"));
    w.click("Edit");
    assert!(w.sees("An agent wrote this step"));
    w.click("Save");
    assert_eq!(w.asked("step_set").unwrap(), json!({"project": "acme", "instead_of": "Generate the client", "step": {"name": "Generate the client", "app": "acme-web", "command": "npm run gen", "makes": ["src/gen"], "from": ["schema.json"], "heavy": false, "risky": false}}));
    assert!(w.sees("Migrate, npm run migrate in acme-api, Done, Risky"));
    // A risky step runs again with them, so that is asked first.
    w.click("Run them all now");
    assert!(w.sees("Run Migrate?") && w.asked("init").is_none());
    w.click("Run it");
    assert_eq!((&w.asked("init").unwrap()["env"], &w.asked("init").unwrap()["confirm_risky"]), (&json!("local"), &json!(true)));
}

#[test]
fn sharing_gives_a_link() {
    let mut w = Hand::new(&["acme"], &["acme"]);
    w.click("acme, running");
    w.click("Sharing");
    w.nth("Share", 1);
    assert!(w.asked("share").is_none());
    w.nth("Share", 2);
    assert_eq!(w.asked("share").unwrap(), json!({"project": "acme", "app": "acme-web", "public": false, "minutes": 60, "with": ["acme-api"]}));
    assert!(w.sees("https://a-b.trycloudflare.com") && w.sees("482109"));
}

#[test]
fn a_failed_job_is_told() {
    let (fake, good) = engine(&["acme"], &["acme"]);
    let choose = chooser(&fake);
    motion::set_level(motion::Level::Off);
    let ask: Ask = Arc::new(move |c, op, a| if op == "job" { Ok(json!({"lines": ["one"], "error": "port 3000 is taken"})) } else { good(c, op, a) });
    let h = Harness::builder().with_size(vec2(900.0, 700.0)).build_eframe(move |cc| {
        apply(&cc.egui_ctx);
        App::new(&cc.egui_ctx, ask, choose)
    });
    let mut w = Hand { h, engine: engine(&[], &[]).0 };
    w.rest();
    w.click("acme, running");
    w.click("Restart");
    assert!(w.sees("That didn't work") && w.sees("port 3000 is taken"));
    w.click("Close");
    assert!(!w.sees("port 3000 is taken") && w.sees("Restart"));
}

#[test]
fn bypass_mode_is_turned_on_shown_and_ended() {
    let mut w = Hand::new(&["acme"], &[]);
    w.click("Settings");
    for _ in 0..10 {
        w.rest();
    }
    assert!(w.sees("Agents: bypass mode") && !w.sees("Bypass mode for agents, until"));
    assert!(w.sees("bypass mode on for 4 h, by the window") && w.sees("ran \"git push\" in acme-api"));
    w.click("Turn on");
    // What it lifts and what it never lifts are said before.
    assert!(w.sees("press in environments connected to real services") && w.sees("protected environments: their name is still typed by a person"));
    assert!(w.asked("bypass_set").is_none());
    // The dialog's, after the row's.
    w.nth("Turn on", 1);
    assert_eq!(w.asked("bypass_set").unwrap(), json!({"minutes": 60}));
    for _ in 0..5 {
        w.rest();
    }
    // A banner across every page, which ends it.
    let until = data::clock(1_900_000_000 + 3600);
    assert!(w.sees(&format!("Bypass mode for agents, until {until}")));
    w.click("Projects");
    assert!(w.sees("Bypass mode for agents, until"));
    w.click("End now");
    assert_eq!(w.asked("bypass_set").unwrap(), json!({"minutes": null}));
    for _ in 0..5 {
        w.rest();
    }
    assert!(!w.sees("Bypass mode for agents, until"));
}

/// A question as the engine gives it.
fn question(id: u64, more: Value) -> Value {
    let mut q = json!({"id": id, "title": "Press \"Deploy\" of shop in demo?", "text": "Project shop in /home/sam/shop, environment demo.\nIn api:\n    npm run deploy\n    deploy: git push && ./release.sh https://example.com\nIt is risky: it may push, undo, delete or deploy.",
        "typed": null, "danger": true, "asked": forge::bypass::now() - 5, "by": "forge press shop Deploy, in /home/sam/shop"});
    for (k, v) in more.as_object().into_iter().flatten() {
        q[k] = v.clone();
    }
    q
}
fn typed_question(id: u64) -> Value {
    question(id, json!({"title": "Start shop in live?", "text": "Project shop in /home/sam/shop, environment live, which is protected.", "typed": "live", "by": "forge start shop live, in /home/sam/shop"}))
}

#[test]
fn a_command_waits_for_a_click() {
    let mut w = Hand::new(&["acme"], &["acme"]);
    w.click("acme, running");
    w.ask(&[question(1, json!({}))]);
    assert!(w.sees("Press \"Deploy\" of shop in demo?") && w.sees("environment demo.") && w.sees("deploy: git push && ./release.sh https://example.com"));
    assert!(w.sees("Asked just now by a command in a terminal on this computer. It may be you or a coding agent:") && w.sees("forge press shop Deploy, in /home/sam/shop"));
    // Whoever pressed something else at that moment allows nothing.
    assert!(!w.can_allow());
    w.h.get_by_label("Allow").click();
    w.h.step();
    assert!(w.asked("approve").is_none());
    w.read_it();
    w.click("Allow");
    assert_eq!(w.asked("approve").unwrap(), json!({"id": 1, "yes": true, "typed": null}));
    assert!(w.sees("Allowed") && !w.sees("Press \"Deploy\"") && w.h.state().at.project == "acme");
    // The click that brings the window to the front is none either.
    w.ask(&[question(2, json!({}))]);
    w.read_it();
    assert!(w.can_allow());
    w.h.event(egui::Event::WindowFocused(true));
    w.click("Allow");
    assert_eq!(w.times("approve"), 1);
    w.click("Deny");
    assert_eq!(w.asked("approve").unwrap(), json!({"id": 2, "yes": false, "typed": null}));
    assert!(w.sees("Denied") && w.h.state().asking.is_none());
}

#[test]
fn no_key_allows_a_question() {
    let mut w = Hand::new(&MANY, &["acme"]);
    w.write("Search projects", "bill");
    w.ask(&[question(1, json!({}))]);
    // Written in the window or somewhere else, it goes nowhere.
    for key in [egui::Key::Enter, egui::Key::Space, egui::Key::Tab, egui::Key::Enter, egui::Key::Escape] {
        w.h.event(egui::Event::Text("x".into()));
        w.h.key_press(key);
        w.h.step();
    }
    w.read_it();
    for key in [egui::Key::Enter, egui::Key::Space, egui::Key::Slash] {
        w.h.get_by_label("Allow").focus();
        w.h.key_press(key);
        w.h.step();
        w.h.key_press(key);
        w.rest();
    }
    assert!(w.can_allow() && w.asked("approve").is_none());
    // Escape is a no, once it can be read.
    w.key(egui::Key::Escape);
    assert_eq!(w.asked("approve").unwrap(), json!({"id": 1, "yes": false, "typed": null}));
    // The search is as it was, and typing goes on there.
    assert!(w.h.state().asking.is_none() && w.h.state().find == "bill");
    w.h.event(egui::Event::Text("ing".into()));
    w.rest();
    assert_eq!(w.h.state().find, "billing");
}

#[test]
fn a_protected_name_is_typed_into_the_question() {
    let mut w = Hand::new(&["acme"], &[]);
    w.ask(&[typed_question(1)]);
    w.read_it();
    assert!(!w.can_allow());
    w.write("Type live to confirm", "liv");
    assert!(!w.can_allow());
    w.click("Allow");
    assert!(w.asked("approve").is_none());
    w.write("Type live to confirm", "e");
    assert!(w.can_allow());
    w.key(egui::Key::Enter);
    assert!(w.asked("approve").is_none(), "a key never allows");
    w.click("Allow");
    assert_eq!(w.asked("approve").unwrap(), json!({"id": 1, "yes": true, "typed": "live"}));
    // A no needs no word.
    w.ask(&[typed_question(2)]);
    w.click("Deny");
    assert_eq!(w.asked("approve").unwrap(), json!({"id": 2, "yes": false, "typed": null}));
}

#[test]
fn questions_come_one_after_the_other() {
    let mut w = Hand::new(&["acme"], &[]);
    w.ask(&[typed_question(1), question(2, json!({}))]);
    assert!(w.sees("Start shop in live?") && !w.sees("Press \"Deploy\"") && w.sees("1 more after this"));
    w.write("Type live to confirm", "live");
    w.read_it();
    // Another one comes, and the word stays.
    w.ask(&[typed_question(1), question(2, json!({})), typed_question(3)]);
    assert!(w.can_allow() && w.sees("2 more after this"));
    w.h.get_by_label("Allow").click();
    w.h.step();
    w.h.step();
    assert!(w.sees("Press \"Deploy\"") && !w.can_allow(), "a second click is not for the next one");
    w.read_it();
    w.click("Allow");
    // It begins without the word of the first.
    assert!(w.sees("Start shop in live?"));
    w.read_it();
    assert!(!w.can_allow());
    w.click("Deny");
    let said: Vec<Value> = w.engine.lock().unwrap().asked.iter().filter(|(op, _)| op == "approve").map(|(_, a)| a.clone()).collect();
    assert_eq!(said, [json!({"id": 1, "yes": true, "typed": "live"}), json!({"id": 2, "yes": true, "typed": null}), json!({"id": 3, "yes": false, "typed": null})]);
}

#[test]
fn a_dialog_waits_behind_a_question() {
    let mut w = Hand::new(&["acme"], &["acme"]);
    w.click("acme, running");
    w.click("Variables");
    w.click("Add one");
    w.write("Name", "TOKEN");
    w.write("Value", "s3c");
    w.ask(&[question(1, json!({}))]);
    assert!(w.sees("Press \"Deploy\"") && !w.sees("Add a variable"));
    // What is still being typed is lost, and sends nothing off.
    w.h.event(egui::Event::Text("oops".into()));
    w.key(egui::Key::Enter);
    assert!(w.asked("env_set").is_none() && w.asked("approve").is_none());
    w.click("Deny");
    assert!(w.sees("Add a variable") && w.sees("TOKEN"));
    // The keyboard is back where it was.
    w.h.event(egui::Event::Text("ret".into()));
    w.rest();
    w.click("Save");
    let saved = w.asked("env_set").unwrap();
    assert_eq!((&saved["name"], &saved["value"]), (&json!("TOKEN"), &json!("s3cret")));
}

#[test]
fn a_question_that_nobody_waits_for_goes_away() {
    let mut w = Hand::new(&["acme"], &[]);
    w.ask(&[question(1, json!({}))]);
    assert!(w.h.state().asking.is_some());
    w.ask(&[]);
    assert!(w.h.state().asking.is_none() && !w.sees("Press \"Deploy\""));
    w.rest();
    assert!(w.sees("Nobody waits for that answer any more"));
    // It ended while the answer was on its way.
    w.ask(&[question(2, json!({}))]);
    w.engine.lock().unwrap().waiting.clear();
    w.click("Deny");
    assert!(w.sees("the command has ended") && w.h.state().asking.is_none());
    // The engine wants another word than this window knew: it stays.
    w.ask(&[question(3, json!({}))]);
    w.engine.lock().unwrap().waiting[0]["typed"] = json!("live");
    w.read_it();
    w.click("Allow");
    assert!(w.sees("type live to confirm") && w.h.state().asking.is_some());
}

#[test]
fn questions_that_wait_already_are_found_and_so_are_those_of_a_paired_computer() {
    motion::set_level(motion::Level::Off);
    let (fake, home) = laptop();
    fake.lock().unwrap().waiting = vec![question(7, json!({}))];
    type Seen = Arc<Mutex<Vec<(Option<String>, String)>>>;
    let seen: Seen = Arc::default();
    let log = seen.clone();
    let own = Arc::new(Mutex::new(vec![typed_question(1)]));
    let ask: Ask = Arc::new(move |computer, op, a| {
        log.lock().unwrap().push((computer.map(String::from), op.into()));
        match (computer, op) {
            (None, "approvals") => Ok(json!(*own.lock().unwrap())),
            (None, "approve") => { own.lock().unwrap().clear(); Ok(json!(true)) }
            _ => home(computer, op, a),
        }
    });
    let choose = chooser(&fake);
    let h = Harness::builder().with_size(vec2(1180.0, 900.0)).build_eframe(move |cc| {
        apply(&cc.egui_ctx);
        App::new(&cc.egui_ctx, ask, choose)
    });
    let mut w = Hand { h, engine: fake };
    for _ in 0..4 {
        w.rest();
    }
    // This window opened after it was asked, and shows its own computer's first.
    assert!(w.sees("Start shop in live?") && w.sees("on this computer."));
    w.click("Deny");
    w.rest();
    assert!(w.sees("Press \"Deploy\"") && w.sees("by a command in a terminal on DESK."));
    w.read_it();
    w.click("Allow");
    let answered: Vec<_> = seen.lock().unwrap().iter().filter(|(_, op)| op == "approve").map(|(c, _)| c.clone()).collect();
    assert_eq!(answered, [None, Some("k".to_string())]);
    assert!(w.engine.lock().unwrap().waiting.is_empty());
}

#[test]
fn a_paired_computer_gets_its_own_limits() {
    motion::set_level(motion::Level::Off);
    let (fake, home) = engine(&["acme"], &[]);
    let ask: Ask = Arc::new(move |computer, op, a| match (computer, op) {
        (None, "computers") => Ok(json!({"own": "LAPTOP", "computers": [{"key": "k", "name": "DESK", "sync": true}]})),
        _ => home(computer, op, a).map(|v| if op == "limits_set" { json!({"computer": computer}) } else { v }),
    });
    type Seen = Arc<Mutex<Vec<(Option<String>, String)>>>;
    let seen: Seen = Arc::default();
    let log = seen.clone();
    let ask: Ask = Arc::new(move |computer, op, a| {
        log.lock().unwrap().push((computer.map(String::from), op.into()));
        ask(computer, op, a)
    });
    let choose = chooser(&fake);
    let mut h = Harness::builder().with_size(vec2(1180.0, 1600.0)).build_eframe(move |cc| {
        apply(&cc.egui_ctx);
        App::new(&cc.egui_ctx, ask, choose)
    });
    let rest = |h: &mut Harness<'static, App>, n: usize| for _ in 0..n {
        h.step();
        std::thread::sleep(Duration::from_millis(15));
    };
    rest(&mut h, 20);
    h.state_mut().at.computer = Some("k".into());
    h.state_mut().go(Page::Settings);
    rest(&mut h, 40);
    assert!(h.query_by_label("Add to PATH").is_none(), "its PATH is changed there");
    h.get_all_by(|n| n.label().as_deref() == Some("When Orbit gaming mode is on") && n.role() == Role::CheckBox).next().unwrap().click();
    rest(&mut h, 20);
    let seen = seen.lock().unwrap();
    assert!(seen.contains(&(Some("k".into()), "limits".into())));
    assert!(seen.contains(&(Some("k".into()), "limits_set".into())) && !seen.contains(&(None, "limits_set".into())));
    assert!(fake.lock().unwrap().asked.iter().any(|(op, _)| op == "limits_set"));
}

// pictures --------------------------------------------------------------------------------------------------------------------

/// A laptop with nothing of its own, paired with the computer at home.
fn laptop() -> (Engine, Ask) {
    let (fake, home) = engine(&["acme"], &["acme"]);
    let ask: Ask = Arc::new(move |computer, op, a| match (computer, op) {
        (None, "computers") => Ok(json!({"own": "LAPTOP", "computers": [{"key": "k", "name": "DESK", "sync": true}]})),
        (None, "overview") => Ok(json!({"name": "LAPTOP", "addresses": [], "problems": ["Docker isn't installed"], "projects": []})),
        (Some("k"), "open") => home(computer, op, a).or(Ok(json!({"address": "http://localhost:3000", "notes": ["Port 4000 is used by another program"]}))),
        (Some("k"), "status") => home(computer, op, a).map(|mut s| {
            for (i, app) in s["apps"].as_array_mut().unwrap().iter_mut().enumerate() {
                app["here"] = json!(format!("localhost:{}", 3000 + i * 1000));
            }
            s
        }),
        _ => home(computer, op, a),
    });
    (fake, ask)
}

#[test]
fn a_laptop_begins_at_the_computer_at_home() {
    motion::set_level(motion::Level::Off);
    let (fake, ask) = laptop();
    let choose = chooser(&fake);
    let mut h = Harness::builder().with_size(vec2(1100.0, 900.0)).build_eframe(move |cc| {
        apply(&cc.egui_ctx);
        App::new(&cc.egui_ctx, ask, choose)
    });
    for _ in 0..40 {
        h.step();
        std::thread::sleep(Duration::from_millis(15));
    }
    assert_eq!(h.state().at.computer.as_deref(), Some("k"));
    h.state_mut().open_project("acme");
    for _ in 0..40 {
        h.step();
        std::thread::sleep(Duration::from_millis(15));
    }
    h.get_by_label("Close them here").click();
    for _ in 0..20 {
        h.step();
        std::thread::sleep(Duration::from_millis(15));
    }
    assert!(fake.lock().unwrap().asked.iter().any(|(op, a)| op == "close_here" && a["project"] == "acme"));
}

/// Draws pages without a screen, to look at them.
#[test]
fn pictures() {
    let Some(to) = std::env::var_os("FORGE_SHOTS").map(std::path::PathBuf::from) else { return };
    motion::set_level(motion::Level::Off);
    let draw = |name: &str, size: egui::Vec2, scale: f32, projects: &[&'static str], prepare: &dyn Fn(&mut App)| {
        let ctx = egui::Context::default();
        apply(&ctx);
        let (fake, ask) = if name == "laptop" { laptop() } else { engine(projects, &["acme", "shop"]) };
        if name.starts_with("banner") {
            let mut s = fake.lock().unwrap();
            (s.bypass, s.command) = (Some(forge::bypass::now() + 4 * 3600), true);
        }
        let mut app = App::new(&ctx, ask, chooser(&fake));
        prepare(&mut app);
        let mut tex: HashMap<egui::TextureId, Tex> = HashMap::new();
        let mut last = None;
        for i in 0..14 {
            // Allow is ready in the last one.
            if i == 13 && name.contains("approval") {
                std::thread::sleep(Duration::from_millis(400));
            }
            let mut raw = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)), time: Some(20.0 + i as f64), ..Default::default() };
            raw.viewports.insert(egui::ViewportId::ROOT, egui::ViewportInfo { native_pixels_per_point: Some(scale), ..Default::default() });
            let mut out = ctx.run_ui(raw, |ui| app.frame(ui));
            for (id, d) in out.textures_delta.set.iter().flat_map(|(id, ds)| ds.iter().map(move |d| (id, d))) {
                let egui::ImageData::Color(img) = &d.image;
                match d.pos {
                    None => drop(tex.insert(*id, Tex { w: img.size[0], h: img.size[1], px: img.pixels.clone() })),
                    Some([x0, y0]) => {
                        let t = tex.get_mut(id).unwrap();
                        for y in 0..img.size[1] {
                            for x in 0..img.size[0] {
                                t.px[(y0 + y) * t.w + x0 + x] = img.pixels[y * img.size[0] + x];
                            }
                        }
                    }
                }
            }
            out.textures_delta.clear();
            last = Some(out);
            std::thread::sleep(Duration::from_millis(15));
        }
        let out = last.unwrap();
        let shapes = ctx.tessellate(out.shapes, out.pixels_per_point);
        let mut canvas = Canvas::new((size.x * scale) as usize, (size.y * scale) as usize);
        canvas.draw(&shapes, &tex, out.pixels_per_point);
        canvas.save(&to.join(format!("{name}.png")));
    };
    let wide = vec2(1180.0, 780.0);
    let tab = |tab: Tab| move |app: &mut App| {
        app.open_project("acme");
        app.at.tab = tab;
    };
    set_choice(Choice::Fixed(ThemeId::Dark), Accent::Ember);
    draw("projects", wide, 1.0, &MANY, &|_| {});
    draw("none", wide, 1.0, &[], &|_| {});
    draw("overview", vec2(1180.0, 1250.0), 1.0, &MANY, &tab(Tab::Overview));
    draw("problem", vec2(1180.0, 1100.0), 1.0, &MANY, &|a| a.open_project("shop"));
    draw("logs", wide, 1.0, &MANY, &tab(Tab::Logs));
    draw("environments", wide, 1.0, &MANY, &tab(Tab::Environments));
    draw("environment", vec2(1180.0, 1750.0), 1.0, &MANY, &|a| { tab(Tab::Environments)(a); a.at.env = Some("local".into()) });
    draw("conflicts", vec2(1180.0, 900.0), 1.0, &MANY, &|a| {
        tab(Tab::Environments)(a);
        a.at.env = Some("local".into());
        let items = ["API_KEY", "STRIPE_SECRET", "JWT_SECRET"].map(|n| (n.to_string(), n.to_string())).to_vec();
        a.dialog = Some(project::conflicts("Replace saved values?", "1 new. These have another value in local already. The ticked ones are replaced, the others keep the value Forge has.".into(), items, "Save", |_, _| {}));
    });
    draw("export", vec2(1180.0, 900.0), 1.0, &MANY, &|a| {
        tab(Tab::Environments)(a);
        a.at.env = Some("local".into());
        a.dialog = Some(project::saved_file("4 values of local".into(), String::new(), "/home/sam/Downloads/acme-local.env".into()));
    });
    draw("import-file", vec2(1180.0, 900.0), 1.0, &MANY, &|a| {
        tab(Tab::Environments)(a);
        a.at.env = Some("local".into());
        project::import_text(a, json!({"project": "acme", "env": "local"}), "", &[("*".into(), "Every app".into())], "Saved");
    });
    draw("sharing", wide, 1.0, &MANY, &tab(Tab::Sharing));
    draw("shared", wide, 1.0, &MANY, &|a| {
        tab(Tab::Sharing)(a);
        a.dialog = Some(Dialog::say("Shared", "Close", dialog::Extra::Links(vec![("web".into(), "https://a-b.trycloudflare.com".into()), ("Passcode".into(), "482109".into())])));
    });
    draw("laptop", vec2(1180.0, 900.0), 1.0, &MANY, &|a| { a.open_project("acme"); a.at.computer = Some("k".into()); });
    draw("about", wide, 1.0, &MANY, &tab(Tab::About));
    draw("devices", wide, 1.0, &MANY, &|a| a.go(Page::Devices));
    draw("clean", wide, 1.0, &MANY, &|a| pages::clean(a, None));
    draw("settings", vec2(1180.0, 1700.0), 1.0, &MANY, &|a| a.go(Page::Settings));
    draw("banner", wide, 1.0, &MANY, &|_| {});
    draw("banner-settings", vec2(1180.0, 1700.0), 1.0, &MANY, &|a| a.go(Page::Settings));
    draw("bypass-confirm", vec2(1180.0, 900.0), 1.0, &MANY, &|a| {
        a.go(Page::Settings);
        pages::bypass_confirm(a);
    });
    let asks = |all: Vec<Value>| move |a: &mut App| {
        a.go(Page::Settings);
        a.link.asked(json!(all));
    };
    let long = question(1, json!({"text": format!("Project shop in /home/sam/shop, environment demo.\nIn api:\n    npm run deploy\n    deploy: {}\nIt is risky: it may push, undo, delete or deploy.\nIt reaches real services: AWS, postgres.", "node scripts/release.js --channel=stable && ".repeat(60))}));
    draw("approval", wide, 1.0, &MANY, &asks(vec![question(1, json!({}))]));
    draw("approval-typed", wide, 1.0, &MANY, &asks(vec![typed_question(1), question(2, json!({}))]));
    draw("approval-long", vec2(760.0, 520.0), 1.0, &MANY, &asks(vec![long]));
    draw("small", vec2(760.0, 520.0), 1.5, &MANY, &tab(Tab::Overview));
    draw("small-projects", vec2(760.0, 520.0), 1.0, &MANY, &|_| {});
    draw("folders", wide, 1.0, &MANY, &|a| pages::folders(a, "/home/sam".into()));
    draw("typed", wide, 1.0, &MANY, &|a| a.start("acme", "sandbox-bigco", true, false));
    for (theme, name) in [(ThemeId::Light, "light"), (ThemeId::Contrast, "contrast")] {
        set_choice(Choice::Fixed(theme), Accent::Ember);
        draw(name, wide, 1.0, &MANY, &tab(Tab::Overview));
        draw(&format!("{name}-projects"), wide, 1.0, &MANY, &|_| {});
        draw(&format!("{name}-approval"), wide, 1.0, &MANY, &asks(vec![question(1, json!({}))]));
        draw(&format!("{name}-approval-typed"), wide, 1.0, &MANY, &asks(vec![typed_question(1), question(2, json!({}))]));
    }
}
