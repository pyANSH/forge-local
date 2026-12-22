//! The window with a made-up engine: what it shows, asks and does. `FORGE_SHOTS=<folder>` also draws every page there.

use super::raster::{Canvas, Tex};
use super::*;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use std::sync::Mutex;

struct Fake {
    projects: Vec<&'static str>,
    on: Vec<(String, String)>,
    asked: Vec<(String, Value)>,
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
    let fake = Arc::new(Mutex::new(Fake { projects: projects.to_vec(), on: on.iter().map(|p| (p.to_string(), "local".into())).collect(), asked: vec![] }));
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
            "overview" => json!({"name": "DESK", "version": "0.1.0", "problems": [], "projects": s.projects.iter().map(|p| {
                let env = running(&s, p);
                json!({"project": p, "folder": folder(p), "last_env": "local",
                    "apps": apps(p).iter().enumerate().map(|(i, a)| json!({"app": a, "up": env.is_some() && (*p != "shop" || i == 0)})).collect::<Vec<_>>(),
                    "envs": [{"env": "local", "protected": false}, {"env": "sandbox-bigco", "protected": true}],
                    "running": env.map(|e| json!({"env": e, "up": if *p == "shop" { 1 } else { 2 }, "all": 2}))})
            }).collect::<Vec<_>>()}),
            "project" => json!({"project": project, "folder": folder(&project), "apps": described, "buttons": [
                {"name": "Only the website", "about": "Enough for design work", "start": [apps(&project)[1]], "agent": true},
                {"name": "Reset demo data", "about": "", "app": apps(&project)[0], "command": "node reset.js", "agent": false}],
                "init": [{"name": "Generate the client", "app": apps(&project)[1], "command": "npm run gen", "makes": ["src/gen"], "from": ["schema.json"], "agent": true, "due": true}], "envs": [
                env("local", json!({"variables": variables, "points": ["before-import"], "seed": {"app": "acme-api", "command": "npm run seed"}})),
                env("sandbox-bigco", json!({"protected": true, "aws": "bigco", "services": [{"service": "postgres", "place": "remote", "chosen": true}]})),
            ]}),
            "status" => match running(&s, &project) {
                Some(e) => json!({"environment": e, "shared": ["acme-web: https://a-b.trycloudflare.com (public, passcode 482109, 52 min left)"], "notes": [],
                    "services": ["postgres: local, localhost:50120", "redis: local, localhost:50121", "opensearch: local, localhost:50122"],
                    "apps": apps(&project).iter().enumerate().map(|(i, a)| {
                        let bad = project == "shop" && i == 1;
                        json!({"app": a, "state": if bad { "stopped" } else { "running" }, "address": format!("http://localhost:{}", 3000 + i), "problem": bad.then_some("Error: connect ECONNREFUSED 127.0.0.1:5432\nsee https://example.com/help")})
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
            _ => json!(true),
        })
    });
    (engine, ask)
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
        let h = Harness::builder().with_size(vec2(1180.0, 1600.0)).build_eframe(move |cc| {
            apply(&cc.egui_ctx);
            App::new(&cc.egui_ctx, ask)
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
    fn key(&mut self, key: egui::Key) {
        self.h.key_press(key);
        self.rest();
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
    assert_eq!(w.asked("button_set").unwrap()["button"], json!({"about": "", "start": ["acme-api", "acme-web"], "commands": {"acme-web": "npm run start:prod"}}));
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
    assert_eq!(w.asked("step_set").unwrap(), json!({"project": "acme", "instead_of": "Generate the client", "step": {"name": "Generate the client", "app": "acme-web", "command": "npm run gen", "makes": ["src/gen"], "from": ["schema.json"]}}));
    w.click("Run them all now");
    assert_eq!(w.asked("init").unwrap()["env"], "local");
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
    let (_, good) = engine(&["acme"], &["acme"]);
    motion::set_level(motion::Level::Off);
    let ask: Ask = Arc::new(move |c, op, a| if op == "job" { Ok(json!({"lines": ["one"], "error": "port 3000 is taken"})) } else { good(c, op, a) });
    let h = Harness::builder().with_size(vec2(900.0, 700.0)).build_eframe(move |cc| {
        apply(&cc.egui_ctx);
        App::new(&cc.egui_ctx, ask)
    });
    let mut w = Hand { h, engine: engine(&[], &[]).0 };
    w.rest();
    w.click("acme, running");
    w.click("Restart");
    assert!(w.sees("That didn't work") && w.sees("port 3000 is taken"));
    w.click("Close");
    assert!(!w.sees("port 3000 is taken") && w.sees("Restart"));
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
    let mut h = Harness::builder().with_size(vec2(1100.0, 900.0)).build_eframe(move |cc| {
        apply(&cc.egui_ctx);
        App::new(&cc.egui_ctx, ask)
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
        let mut app = App::new(&ctx, if name == "laptop" { laptop().1 } else { engine(projects, &["acme", "shop"]).1 });
        prepare(&mut app);
        let mut tex: HashMap<egui::TextureId, Tex> = HashMap::new();
        let mut last = None;
        for i in 0..14 {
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
    draw("environment", vec2(1180.0, 1500.0), 1.0, &MANY, &|a| { tab(Tab::Environments)(a); a.at.env = Some("local".into()) });
    draw("sharing", wide, 1.0, &MANY, &tab(Tab::Sharing));
    draw("shared", wide, 1.0, &MANY, &|a| {
        tab(Tab::Sharing)(a);
        a.dialog = Some(Dialog::say("Shared", "Close", dialog::Extra::Links(vec![("web".into(), "https://a-b.trycloudflare.com".into()), ("Passcode".into(), "482109".into())])));
    });
    draw("laptop", vec2(1180.0, 900.0), 1.0, &MANY, &|a| { a.open_project("acme"); a.at.computer = Some("k".into()); });
    draw("about", wide, 1.0, &MANY, &tab(Tab::About));
    draw("devices", wide, 1.0, &MANY, &|a| a.go(Page::Devices));
    draw("clean", wide, 1.0, &MANY, &|a| pages::clean(a, None));
    draw("settings", vec2(1180.0, 1000.0), 1.0, &MANY, &|a| a.go(Page::Settings));
    draw("small", vec2(760.0, 520.0), 1.5, &MANY, &tab(Tab::Overview));
    draw("small-projects", vec2(760.0, 520.0), 1.0, &MANY, &|_| {});
    draw("folders", wide, 1.0, &MANY, &|a| pages::folders(a, "/home/sam".into()));
    draw("typed", wide, 1.0, &MANY, &|a| a.start("acme", "sandbox-bigco", true, false));
    for (theme, name) in [(ThemeId::Light, "light"), (ThemeId::Contrast, "contrast")] {
        set_choice(Choice::Fixed(theme), Accent::Ember);
        draw(name, wide, 1.0, &MANY, &tab(Tab::Overview));
        draw(&format!("{name}-projects"), wide, 1.0, &MANY, &|_| {});
    }
}
