//! The window. It holds no rules of its own: what is allowed is decided by the engine it asks.

mod data;
mod dialog;
mod pages;
mod project;
mod question;
#[cfg(test)]
mod raster;
#[cfg(test)]
mod tests;
mod text;
mod theme;

use crate::background::Failure;
use crate::choose::{Choose, Want};
use crate::command;
use data::{Activity, Approval, Bypass, Computers, Devices, Info, Limits, Overview, Settings, Status, Usage, read};
use dialog::Dialog;
use eframe::egui::{self, pos2, vec2};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::io::{BufRead, Write};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, mpsc};
use std::time::{Duration, Instant};
use theme::*;

pub static ICON: &[u8] = include_bytes!("../../icon-64.rgba");

/// Asks the engine: computer, request, its details.
type Ask = Arc<dyn Fn(Option<&str>, &str, Value) -> Result<Value, String> + Send + Sync>;
/// Something a finished request does to the window, on the window's own thread.
type Then = Box<dyn FnOnce(&mut App) + Send>;

#[derive(Clone, Copy, PartialEq)]
enum Page {
    Projects,
    Project,
    Devices,
    Settings,
}
#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Overview,
    Logs,
    Environments,
    Sharing,
    About,
}

/// What the window shows, so also what it asks for.
#[derive(Clone, PartialEq)]
struct View {
    computer: Option<String>,
    page: Page,
    project: String,
    tab: Tab,
    /// The environment being edited.
    env: Option<String>,
    /// The environment picked to run next.
    pick: Option<String>,
    part: Option<String>,
    errors: bool,
}

struct Job {
    op: String,
    lines: Vec<String>,
    error: Option<String>,
}

#[derive(Default)]
struct Shared {
    computers: Computers,
    overview: Option<Arc<Overview>>,
    detail: Option<Arc<(Info, Status)>>,
    log: Option<Arc<str>>,
    /// What the parts of the open project take now.
    usage: Option<Arc<Vec<Usage>>>,
    /// The limits, and whether they count now: of the open project, or of this computer in the settings.
    limits: Option<Arc<Limits>>,
    /// Bypass mode of the computer on screen. An older Forge knows none.
    bypass: Option<Bypass>,
    /// What bypass mode let through, in the settings.
    activity: Option<Arc<Vec<Activity>>>,
    trouble: Option<String>,
    devices: Option<Devices>,
    settings: Option<Settings>,
    /// The command `forge` in a terminal of this computer.
    command: Option<command::Said>,
    /// WSL distributions with a Forge of their own from before.
    older: Vec<String>,
    /// What a project is doing now, by computer and project.
    jobs: HashMap<(Option<String>, String), Job>,
    /// The questions of commands on this computer that wait for a person. None until the other half said so.
    approvals: Option<Vec<Approval>>,
    /// Those that were answered in this window.
    answered: HashSet<u64>,
    toasts: Vec<(String, bool, Instant)>,
    then: Vec<Then>,
    view: Option<View>,
    /// Asked to look again now.
    look: bool,
    away: bool,
}

/// What worker threads share with the window.
#[derive(Clone)]
struct Link {
    ask: Ask,
    choose: Choose,
    shared: Arc<Mutex<Shared>>,
    wake: Arc<Condvar>,
    ctx: egui::Context,
}
impl Link {
    fn get(&self) -> MutexGuard<'_, Shared> {
        self.shared.lock().unwrap_or_else(|e| e.into_inner())
    }
    fn then(&self, act: impl FnOnce(&mut App) + Send + 'static) {
        self.get().then.push(Box::new(act));
        self.ctx.request_repaint();
    }
    fn toast(&self, said: impl Into<String>, good: bool) {
        self.get().toasts.push((said.into(), good, Instant::now()));
        self.ctx.request_repaint();
    }
    /// The questions that wait on this computer now, as the other half tells them whenever one comes or goes.
    fn asked(&self, all: Value) {
        if let Ok(all) = read(all) {
            self.get().approvals = Some(all);
            self.ctx.request_repaint();
        }
    }
    fn look_again(&self) {
        self.get().look = true;
        self.wake.notify_all();
    }
    /// Runs a longer request and shows its progress.
    fn work(&self, computer: Option<String>, project: &str, op: &str, mut args: Value) -> Result<Value, String> {
        let key = (computer.clone(), project.to_string());
        self.get().jobs.insert(key.clone(), Job { op: op.into(), lines: vec![], error: None });
        self.ctx.request_repaint();
        args["project"] = args.get("project").cloned().unwrap_or(json!(project));
        let run = || {
            let id = (self.ask)(computer.as_deref(), op, args)?["job"].clone();
            let mut misses = 0;
            loop {
                std::thread::sleep(Duration::from_millis(if cfg!(test) { 20 } else { 500 }));
                let now = match (self.ask)(computer.as_deref(), "job", json!({"id": id})) {
                    Ok(now) => now,
                    Err(_) if misses < 20 => { misses += 1; continue }
                    Err(e) => return Err(e),
                };
                misses = 0;
                let lines: Vec<String> = now["lines"].as_array().into_iter().flatten().filter_map(|l| l.as_str().map(String::from)).collect();
                if let Some(job) = self.get().jobs.get_mut(&key)
                    && job.lines != lines
                {
                    job.lines = lines;
                    self.ctx.request_repaint();
                }
                if let Some(error) = now["error"].as_str() {
                    return Err(error.into());
                }
                if let Some(result) = now.get("result") {
                    return Ok(result.clone());
                }
            }
        };
        let end = run();
        {
            let mut shared = self.get();
            match &end {
                Ok(_) => { shared.jobs.remove(&key); }
                Err(e) => if let Some(job) = shared.jobs.get_mut(&key) { job.error = Some(e.clone()) },
            }
        }
        self.look_again();
        self.ctx.request_repaint();
        end
    }
}

pub struct App {
    link: Link,
    at: View,
    dialog: Option<Dialog>,
    /// A command's question, which comes before the dialog.
    asking: Option<question::Asking>,
    /// The system's own file dialog is open.
    choosing: bool,
    /// The system has no such dialog, so a path is typed.
    no_chooser: bool,
    find: String,
    find_now: bool,
    only_running: bool,
    /// Scroll the page up when it is next drawn.
    to_top: bool,
    /// The colours the title bar was last given.
    bar: Option<Choice>,
}

impl App {
    fn new(ctx: &egui::Context, ask: Ask, choose: Choose) -> App {
        let at = View { computer: None, page: Page::Projects, project: String::new(), tab: Tab::Overview, env: None, pick: None, part: None, errors: false };
        let link = Link { ask, choose, shared: Arc::default(), wake: Arc::default(), ctx: ctx.clone() };
        link.get().view = Some(at.clone());
        let watch = link.clone();
        std::thread::spawn(move || keep_looking(&watch));
        let first = link.clone();
        std::thread::spawn(move || {
            // They can wait already when the window opens. What is told in the meantime is newer.
            let waiting = (first.ask)(None, "approvals", json!({})).and_then(read);
            if let (Ok(waiting), mut s) = (waiting, first.get()) {
                s.approvals.get_or_insert(waiting);
            }
            reload_computers(&first);
            // A laptop that only controls the computer at home begins there.
            let only = Some(first.get().computers.computers.clone()).filter(|c| c.len() == 1).map(|c| c[0].key.clone());
            if let Some(key) = only
                && (first.ask)(None, "overview", json!({})).and_then(read::<Overview>).is_ok_and(|o| o.projects.is_empty())
            {
                first.then(move |app| if app.at.computer.is_none() && app.at.page == Page::Projects { app.at.computer = Some(key) });
            }
            if let Ok(found) = (first.ask)(None, "older", json!({})).and_then(read) {
                first.get().older = found;
                first.ctx.request_repaint();
            }
        });
        App { link, at, dialog: None, asking: None, choosing: false, no_chooser: false, find: String::new(), find_now: false, only_running: false, to_top: false, bar: None }
    }

    /// Does something slow away from the drawing. An error becomes a message.
    fn away(&self, act: impl FnOnce(&Link, Option<String>) -> Result<(), String> + Send + 'static) {
        let (link, computer) = (self.link.clone(), self.at.computer.clone());
        std::thread::spawn(move || {
            if let Err(e) = act(&link, computer) {
                link.toast(e, false);
            }
        });
    }
    /// A longer request about a project; its card shows how it goes, also when it fails.
    fn work(&self, project: &str, op: &'static str, args: Value, then: impl FnOnce(&mut App, Value) + Send + 'static) {
        let project = project.to_string();
        self.away(move |link, computer| {
            match link.work(computer, &project, op, args) {
                Ok(result) => link.then(move |app| then(app, result)),
                // Its own page shows it. On any other page it would go unseen.
                Err(e) => link.then(move |app| if app.at.project != project { app.link.toast(e, false) }),
            }
            Ok(())
        });
    }
    /// A short change, then what it changed.
    fn change(&self, op: &'static str, args: Value, said: impl Into<String>) {
        let said = said.into();
        self.away(move |link, computer| {
            (link.ask)(computer.as_deref(), op, args)?;
            link.toast(said, true);
            link.look_again();
            Ok(())
        });
    }

    fn go(&mut self, page: Page) {
        self.at = View { page, tab: Tab::Overview, env: None, pick: None, part: None, errors: false, project: String::new(), computer: self.at.computer.clone() };
        if page == Page::Devices {
            self.load_devices();
        }
        if page == Page::Settings {
            if self.link.get().settings.is_none() {
                self.load_settings();
            }
            if self.at.computer.is_none() {
                self.command(None);
            }
        }
        self.to_top = true;
    }
    fn open_project(&mut self, project: &str) {
        self.go(Page::Project);
        self.at.project = project.into();
    }
    fn load_devices(&self) {
        self.away(|link, _| {
            let found = (link.ask)(None, "devices", json!({})).and_then(read)?;
            link.get().devices = Some(found);
            link.ctx.request_repaint();
            Ok(())
        });
    }
    fn load_settings(&self) {
        self.away(|link, _| {
            let found = (link.ask)(None, "settings", json!({})).and_then(read)?;
            link.get().settings = Some(found);
            link.ctx.request_repaint();
            Ok(())
        });
    }
    /// Asks about the command `forge` in a terminal, or adds or removes it.
    fn command(&self, on: Option<bool>) {
        if on.is_some() {
            self.link.get().command = None;
        }
        self.away(move |link, _| {
            let done = on.map(|on| (link.ask)(None, "command", json!({"on": on})));
            let now = (link.ask)(None, "command", json!({})).and_then(read);
            link.get().command = now.ok();
            link.ctx.request_repaint();
            done.transpose()?;
            if on == Some(true) {
                link.toast("Added. Open a new terminal to use it.", true);
            }
            Ok(())
        });
    }
    /// Asks for the path of a file in the system's own dialog, away from the drawing. The answer counts only while the
    /// dialog of this window that asked is still open.
    fn pick_file(&mut self, want: Want, then: impl FnOnce(&mut App, String) + Send + 'static) {
        if self.choosing {
            return self.link.toast("The file dialog is opening, or open behind this window", false);
        }
        self.choosing = true;
        let instead = if matches!(want, Want::Save(_)) { "Type the whole path instead" } else { "Paste the text instead" };
        let (link, asked) = (self.link.clone(), self.dialog.as_ref().map(Dialog::nr));
        std::thread::spawn(move || {
            let found = (link.choose)(want);
            link.then(move |app| {
                (app.choosing, app.no_chooser) = (false, found.is_err());
                match found {
                    Ok(Some(path)) if app.dialog.as_ref().map(Dialog::nr) == asked => then(app, path),
                    Ok(_) => {}
                    Err(e) => app.link.toast(format!("{e}. {instead}."), false),
                }
            });
        });
    }
    fn open_page(&self, url: &str) {
        let url = url.to_string();
        self.away(move |link, _| (link.ask)(None, "open_page", json!({"url": url})).map(|_| ()));
    }
    fn open_app(&self, project: &str, app: &str, address: Option<&str>) {
        let (project, app, address) = (project.to_string(), app.to_string(), address.map(String::from));
        self.away(move |link, computer| {
            // An app of another computer comes to an address here first.
            let url = match (&computer, address) {
                (None, Some(address)) => address,
                _ => {
                    let opened = (link.ask)(computer.as_deref(), "open", json!({"project": project, "app": app}))?;
                    for note in opened["notes"].as_array().into_iter().flatten().filter_map(Value::as_str) {
                        link.toast(note, false);
                    }
                    link.look_again();
                    opened["address"].as_str().unwrap_or_default().to_string()
                }
            };
            (link.ask)(None, "open_page", json!({"url": url})).map(|_| ())
        });
    }
    fn copy(&self, text: &str) {
        self.link.ctx.copy_text(text.into());
        self.link.toast("Copied", true);
    }

    /// Starts an environment, after the typed name when it is protected.
    fn start(&mut self, project: &str, env: &str, protected: bool, restart: bool) {
        self.press(project, "start", json!({"env": env, "restart": restart}), protected);
    }
    /// Does something in an environment with one press, after the typed name when it is protected. What may push, undo,
    /// delete or deploy is said first, and runs only after a yes.
    fn press(&mut self, project: &str, op: &'static str, mut args: Value, protected: bool) {
        let risky = self.risky(project, op, &args);
        if !risky.is_empty() && args["confirm_risky"] != true {
            let title = match &risky[..] {
                [(name, _)] => format!("Run {name}?"),
                _ => "Run these?".into(),
            };
            let what = risky.iter().map(|(name, does)| format!("{name}: {does}")).collect::<Vec<_>>().join("\n");
            let p = project.to_string();
            self.dialog = Some(
                Dialog::new(title, "Run it", move |app, _| {
                    args["confirm_risky"] = json!(true);
                    app.press(&p, op, args, protected);
                })
                .text(format!("It may push, undo, delete or deploy, so Forge asks every time.\n{what}"))
                .danger(),
            );
            return;
        }
        let p = project.to_string();
        let env = args["env"].as_str().unwrap_or_default().to_string();
        let begin = move |app: &mut App, confirm: Option<String>| {
            if app.at.project != p {
                app.open_project(&p);
            }
            (app.at.tab, app.at.pick) = (Tab::Overview, None);
            let mut args = args;
            args["confirm"] = json!(confirm);
            app.work(&p, op, args, |app, said| {
                // Only a command that ran once answers with its output.
                if let Some(said) = said.as_str() {
                    app.dialog = Some(Dialog::say("Done", "OK", dialog::Extra::Output(if said.trim().is_empty() { "No output".into() } else { said.into() })));
                }
            });
        };
        if protected {
            self.dialog = Some(Dialog::typed(&env, &format!("{env} is protected"), "It is connected to something that matters. Forge starts it only when a person says so.", "Start", move |app, name| begin(app, Some(name))));
        } else {
            begin(self, None);
        }
    }

    /// What of a press is risky, by the project on screen: names and what they run.
    fn risky(&self, project: &str, op: &str, args: &Value) -> Vec<(String, String)> {
        let Some(detail) = self.link.get().detail.clone().filter(|d| d.0.project == project) else { return vec![] };
        let (info, status) = &*detail;
        // As the start itself does it: what runs in that environment already joins in, and a restart keeps to it.
        let joined: Vec<&str> = status.apps.iter().filter(|_| args["env"] == status.environment.as_str()).map(|a| a.app.as_str()).collect();
        let keeps = !joined.is_empty() && (op == "init" || args["restart"] == true);
        let steps = |only: &[&str]| {
            let starts = |app: &str| joined.contains(&app) || only.contains(&app) || (only.is_empty() && !keeps);
            info.init.iter().flatten().filter(|s| s.risky && (op == "init" || s.due) && starts(&s.app)).map(|s| (s.name.clone(), format!("{} in {}", s.command, s.app))).collect::<Vec<_>>()
        };
        match (op, args["name"].as_str(), args["script"].as_str()) {
            ("start" | "init", ..) => steps(&args["only"].as_array().into_iter().flatten().filter_map(Value::as_str).collect::<Vec<_>>()),
            ("press", Some(name), _) => {
                let Some(b) = info.buttons.iter().flatten().find(|b| b.name == name) else { return vec![] };
                let own = b.risky.then(|| (b.name.clone(), b.does()));
                own.into_iter().chain(if b.command.is_none() { steps(&b.start.iter().map(String::as_str).collect::<Vec<_>>()) } else { vec![] }).collect()
            }
            ("press", None, Some(script)) => {
                let app = args["app"].as_str().unwrap_or_default();
                let Some(s) = info.apps.iter().find(|a| a.app == app).and_then(|a| a.scripts.iter().find(|s| s.name == script)) else { return vec![] };
                let own = (s.risky || s.careful).then(|| (s.name.clone(), format!("{} in {app}", s.text)));
                own.into_iter().chain(if s.serves { steps(&[app]) } else { vec![] }).collect()
            }
            _ => vec![],
        }
    }

    fn busy(&self, project: &str) -> bool {
        self.link.get().jobs.get(&(self.at.computer.clone(), project.to_string())).is_some_and(|j| j.error.is_none())
    }

    // drawing -------------------------------------------------------------------------------------------------------------

    fn frame(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        frame_begin(&ctx);
        let then = std::mem::take(&mut self.link.get().then);
        for act in then {
            act(self);
        }
        if self.bar != Some(choice().0) {
            self.bar = Some(choice().0);
            ctx.send_viewport_cmd(egui::ViewportCommand::SetTheme(match choice().0 {
                Choice::System => egui::SystemTheme::SystemDefault,
                Choice::Fixed(t) if t.is_light() => egui::SystemTheme::Light,
                Choice::Fixed(_) => egui::SystemTheme::Dark,
            }));
        }
        let (minimized, focused) = ctx.input(|i| (i.viewport().minimized == Some(true), i.events.contains(&egui::Event::WindowFocused(true))));
        if focused {
            probe_os_theme(Some(&ctx));
            self.link.look_again();
        }
        // Escape and the mouse's back button lead one step back.
        if self.free() && !ctx.egui_wants_keyboard_input() && ctx.input(|i| i.key_pressed(egui::Key::Escape) || i.pointer.button_pressed(egui::PointerButton::Extra1)) {
            self.back();
        }

        let t = tok();
        egui::Panel::left("nav").resizable(false).show_separator_line(false).exact_size(224.0).frame(egui::Frame::new().fill(t.sidebar).inner_margin(egui::Margin::symmetric(12, 0))).show(ui, |ui| self.sidebar(ui));
        egui::CentralPanel::default().frame(egui::Frame::new().fill(t.bg).inner_margin(egui::Margin { left: 28, right: 28, top: 20, bottom: 8 })).show(ui, |ui| {
            let room = ui.available_rect_before_wrap();
            set_scroll_edge(&ctx, room.right() + 22.0);
            let rect = egui::Rect::from_min_size(room.min, vec2(room.width().min(if self.at.tab == Tab::Logs { f32::INFINITY } else { 1100.0 }), room.height()));
            ui.scope_builder(egui::UiBuilder::new().max_rect(rect).layout(egui::Layout::top_down(egui::Align::Min)), |ui| {
                pages::bypass_banner(self, ui);
                match self.at.page {
                    Page::Projects => pages::projects(self, ui),
                    Page::Project => project::page(self, ui),
                    Page::Devices => pages::devices(self, ui),
                    Page::Settings => pages::settings(self, ui),
                }
            });
        });
        if !question::show(self, &ctx) {
            dialog::show(self, &ctx);
        }
        self.toasts(&ctx);
        {
            let mut shared = self.link.get();
            shared.away = minimized;
            if shared.view.as_ref() != Some(&self.at) {
                let before = shared.view.replace(self.at.clone());
                let changed = |what: fn(&View) -> (Option<String>, String)| before.as_ref().map(what) != Some(what(&self.at));
                if changed(|v| (v.computer.clone(), String::new())) {
                    (shared.overview, shared.trouble) = (None, None);
                }
                if changed(|v| (v.computer.clone(), v.project.clone())) {
                    (shared.detail, shared.usage) = (None, None);
                }
                if before.as_ref().map(|v| (&v.computer, &v.project, v.page)) != Some((&self.at.computer, &self.at.project, self.at.page)) {
                    (shared.limits, shared.activity) = (None, None);
                }
                if changed(|v| (v.computer.clone(), String::new())) {
                    shared.bypass = None;
                }
                shared.log = None;
                shared.look = true;
                self.link.wake.notify_all();
            }
        }
        motion::frame_end(&ctx);
    }

    /// Nothing is over the page.
    fn free(&self) -> bool {
        self.dialog.is_none() && self.asking.is_none()
    }
    fn back(&mut self) {
        if self.at.env.take().is_none() && self.at.page != Page::Projects {
            self.go(Page::Projects);
        }
    }

    fn sidebar(&mut self, ui: &mut egui::Ui) {
        let t = tok();
        ui.add_space(18.0);
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), egui::Sense::hover());
        logo(ui.painter(), pos2(r.left() + 16.0, r.center().y), 8.5);
        ui.painter().text(pos2(r.left() + 32.0, r.center().y), egui::Align2::LEFT_CENTER, "Forge", semibold(15.0), t.text1);
        ui.add_space(12.0);

        let (computers, running, trouble, known) = {
            let s = self.link.get();
            let running: Vec<(String, &str)> = s.overview.iter().flat_map(|o| &o.projects).filter(|p| p.running.is_some()).map(|p| (p.project.clone(), p.state())).collect();
            (s.computers.clone(), running, s.trouble.is_some(), s.overview.is_some())
        };
        if !computers.computers.is_empty() {
            let name = |key: &Option<String>| computers.computers.iter().find(|c| Some(&c.key) == key.as_ref()).map_or(computers.own.clone(), |c| c.name.clone());
            let mut to = self.at.computer.clone();
            let shown = name(&to);
            let chooser = egui::ComboBox::from_id_salt("computer").width(ui.available_width()).selected_text(&shown).show_ui(ui, |ui| {
                for key in std::iter::once(None).chain(computers.computers.iter().map(|c| Some(c.key.clone()))) {
                    let label = name(&key);
                    ui.selectable_value(&mut to, key, label);
                }
            });
            chooser.response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, format!("Computer: {shown}")));
            if to != self.at.computer {
                self.at.computer = to;
                self.go(Page::Projects);
            }
            ui.add_space(4.0);
        }

        let mut active = None;
        for (label, page) in [("Projects", Page::Projects), ("Devices", Page::Devices), ("Settings", Page::Settings)] {
            let count = (page == Page::Projects && !running.is_empty()).then(|| running.len().to_string());
            let here = self.at.page == page || (page == Page::Projects && self.at.page == Page::Project && !running.iter().any(|(p, _)| *p == self.at.project));
            let r = nav_item(ui, label, here, count.as_deref().map(|c| (c, Tone::Ok)));
            if here {
                active = Some(r.rect);
            }
            if r.clicked() {
                self.go(page);
            }
        }
        if !running.is_empty() {
            ui.add_space(10.0);
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), egui::Sense::hover());
            ui.painter().text(pos2(r.left() + 12.0, r.center().y), egui::Align2::LEFT_CENTER, "RUNNING", medium(11.0), t.text3);
            egui::ScrollArea::vertical().max_height((ui.available_height() - 60.0).max(40.0)).show(ui, |ui| {
                for (project, state) in &running {
                    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), egui::Sense::click());
                    let here = self.at.page == Page::Project && self.at.project == *project;
                    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, here, format!("{project}, {state}")));
                    let h = motion::anim(ui.ctx(), resp.id, resp.hovered(), motion::FAST);
                    if here || h > 0.0 {
                        ui.painter().rect_filled(r, 8.0, if here { t.nav_on } else { t.hover.gamma_multiply(h) });
                    }
                    status_dot(ui.painter(), pos2(r.left() + 20.0, r.center().y), if self.busy(project) { "starting" } else { state }, None, ui.input(|i| i.time) as f32);
                    text::put(ui.painter(), pos2(r.left() + 38.0, r.center().y), egui::Align2::LEFT_CENTER, project, regular(13.0), if here { t.text1 } else { mix(t.text2, t.text1, h) }, r.width() - 48.0);
                    if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                        self.open_project(project);
                    }
                }
            });
        }
        // One accent bar slides to the page on screen.
        let id = egui::Id::unique("nav-bar");
        let seen = motion::anim(ui.ctx(), id.with("a"), active.is_some(), motion::BASE);
        if let Some(r) = active {
            let (top, bottom) = motion::stretch(ui.ctx(), id.with("y"), r.center().y - 8.0, r.center().y + 8.0);
            ui.painter().rect_filled(egui::Rect::from_min_max(pos2(r.left(), top), pos2(r.left() + 2.0, bottom)), 1.0, t.accent.gamma_multiply(seen));
        }

        let foot = egui::Rect::from_min_max(pos2(ui.max_rect().left(), ui.max_rect().bottom() - 50.0), ui.max_rect().max);
        ui.painter().rect_filled(egui::Rect::from_min_size(foot.min, vec2(foot.width(), 1.0)), 0.0, t.hairline);
        let where_ = self.at.computer.as_ref().and_then(|k| computers.computers.iter().find(|c| c.key == *k)).map_or("this computer", |c| &c.name);
        let said = if trouble { "Can't be reached".into() } else { format!("Running on {where_}") };
        status_dot(ui.painter(), pos2(foot.left() + 16.0, foot.center().y), if trouble { "crashed" } else if known { "running" } else { "starting" }, None, ui.input(|i| i.time) as f32);
        text::put(ui.painter(), pos2(foot.left() + 34.0, foot.center().y), egui::Align2::LEFT_CENTER, &said, regular(12.5), t.text2, foot.width() - 40.0);
    }

    fn toasts(&mut self, ctx: &egui::Context) {
        let toasts = {
            let mut s = self.link.get();
            s.toasts.retain(|(said, good, at)| at.elapsed() < Duration::from_millis((if *good { 3000 } else { 6000 }).max(said.len() as u64 * 60)));
            let over = s.toasts.len().saturating_sub(4);
            s.toasts.drain(..over);
            s.toasts.clone()
        };
        if toasts.is_empty() {
            return;
        }
        let t = tok();
        ctx.request_repaint_after(Duration::from_millis(250));
        egui::Area::new(egui::Id::unique("toasts")).order(egui::Order::Tooltip).anchor(egui::Align2::CENTER_BOTTOM, vec2(0.0, -20.0)).interactable(false).show(ctx, |ui| {
            for (said, good, _) in toasts {
                egui::Frame::new().fill(t.surface3).stroke(egui::Stroke::new(1.0, if good { t.hairline_strong } else { alpha(t.bad, 0.5) })).corner_radius(10.0).shadow(t.e2.key).inner_margin(egui::Margin::symmetric(16, 10)).show(ui, |ui| {
                    ui.set_max_width(520.0);
                    ui.label(rt(said, Type::Body, t.text1));
                });
            }
        });
    }
}

impl eframe::App for App {
    fn clear_color(&self, visuals: &egui::Visuals) -> [f32; 4] {
        visuals.panel_fill.to_normalized_gamma_f32()
    }
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.frame(ui);
    }
}

fn reload_computers(link: &Link) {
    if let Ok(found) = (link.ask)(None, "computers", json!({})).and_then(read) {
        link.get().computers = found;
        link.ctx.request_repaint();
    }
}

/// Asks for what is on screen, again every few seconds, and at once when the view changes.
fn keep_looking(link: &Link) {
    loop {
        let view = {
            let mut s = link.get();
            s.look = false;
            s.view.clone().filter(|_| !s.away)
        };
        if let Some(view) = view {
            let found = look(link, &view);
            let mut s = link.get();
            // An answer about a page that is no longer open is dropped.
            if s.view.as_ref() == Some(&view) {
                let changed = match found {
                    Ok(Found { overview, detail, log, usage, limits, bypass, activity }) => {
                        let changed = s.overview.as_ref() != Some(&overview) || s.detail != detail || s.log != log || s.usage != usage || s.limits != limits || s.bypass != bypass || s.activity != activity || s.trouble.is_some();
                        (s.overview, s.detail, s.log, s.usage, s.limits, s.bypass, s.activity, s.trouble) = (Some(overview), detail, log, usage, limits, bypass, activity, None);
                        changed
                    }
                    Err(e) => {
                        let changed = s.trouble.as_ref() != Some(&e);
                        s.trouble = Some(e);
                        changed
                    }
                };
                if changed {
                    link.ctx.request_repaint();
                }
            }
        }
        let s = link.get();
        if !s.look {
            drop(link.wake.wait_timeout_while(s, Duration::from_secs(3), |s| !s.look));
        }
    }
}

/// What one look found for the page on screen.
struct Found {
    overview: Arc<Overview>,
    detail: Option<Arc<(Info, Status)>>,
    log: Option<Arc<str>>,
    usage: Option<Arc<Vec<Usage>>>,
    limits: Option<Arc<Limits>>,
    bypass: Option<Bypass>,
    activity: Option<Arc<Vec<Activity>>>,
}
fn look(link: &Link, view: &View) -> Result<Found, String> {
    let ask = |op: &str, args: Value| (link.ask)(view.computer.as_deref(), op, args);
    let overview: Overview = ask("overview", json!({})).and_then(read)?;
    // An older Forge knows no limits, bypass mode or activity, so nothing of them is shown.
    let bypass = ask("bypass", json!({})).and_then(read).ok();
    if view.page != Page::Project || !overview.projects.iter().any(|p| p.project == view.project) {
        // The settings are about the computer on screen, like everything else.
        let settings = view.page == Page::Settings;
        let limits = settings.then(|| ask("limits", json!({})).and_then(read).ok().map(Arc::new)).flatten();
        let activity = settings.then(|| ask("activity", json!({})).and_then(read).ok().map(Arc::new)).flatten();
        return Ok(Found { overview: Arc::new(overview), detail: None, log: None, usage: None, limits, bypass, activity });
    }
    let project = json!({"project": view.project});
    // Docker takes a moment for the numbers, so they are asked beside the rest, and only where they are shown.
    let (info, status, usage, limits) = std::thread::scope(|s| {
        let info = s.spawn(|| ask("project", project.clone()).and_then(read::<Info>));
        let usage = s.spawn(|| (view.tab == Tab::Overview).then(|| ask("usage", project.clone()).and_then(read::<Vec<Usage>>).ok()).flatten());
        let limits = s.spawn(|| ask("limits", project.clone()).and_then(read::<Limits>).ok());
        let status = ask("status", project.clone()).and_then(read::<Status>);
        (info.join().unwrap_or_else(|_| Err("the project couldn't be read".into())), status, usage.join().ok().flatten(), limits.join().ok().flatten())
    });
    let (info, status) = (info?, status?);
    let usage = usage.filter(|_| status.running().is_some()).map(Arc::new);
    let mut log = None;
    if view.tab == Tab::Logs && status.running().is_some() {
        let parts = status.parts();
        if let Some(part) = view.part.as_ref().filter(|p| parts.contains(p)).or(parts.first()) {
            let said = ask("logs", json!({"project": view.project, "part": part, "errors": view.errors}))?;
            log = Some(said.as_str().map(str::trim).filter(|s| !s.is_empty()).unwrap_or("Nothing yet").into());
        }
    }
    Ok(Found { overview: Arc::new(overview), detail: Some(Arc::new((info, status))), log, usage, limits: limits.map(Arc::new), bypass, activity: None })
}

// the process -------------------------------------------------------------------------------------------------------------

/// The chosen look, kept for this device only.
fn look_file() -> Option<std::path::PathBuf> {
    if cfg!(test) {
        return None;
    }
    Some(forge::model::data_dir().ok()?.join("look"))
}
fn read_look() -> (Choice, Accent) {
    let kept = look_file().and_then(|f| std::fs::read_to_string(f).ok()).unwrap_or_default();
    let mut words = kept.split_whitespace();
    (words.next().and_then(Choice::parse).unwrap_or(Choice::System), words.next().and_then(Accent::parse).unwrap_or(Accent::Ember))
}
fn keep_look(theme: Choice, accent: Accent) {
    set_choice(theme, accent);
    if let Some(file) = look_file() {
        std::fs::write(file, format!("{} {}\n", theme.key(), accent.key())).ok();
    }
}

/// Who waits for which answer, by the number of its question.
type Waiting = Arc<Mutex<HashMap<u64, mpsc::Sender<Result<Value, String>>>>>;

/// The window's process: asks over its standard output, hears over its standard input.
pub fn run() -> Result<(), Failure> {
    let waiting: Waiting = Arc::default();
    let next = AtomicU64::new(1);
    let asked = waiting.clone();
    let ask: Ask = Arc::new(move |computer, op, args| {
        let id = next.fetch_add(1, Ordering::Relaxed);
        let (tell, hear) = mpsc::channel();
        asked.lock().unwrap_or_else(|e| e.into_inner()).insert(id, tell);
        let mut out = std::io::stdout().lock();
        writeln!(out, "{}", json!({"id": id, "computer": computer, "op": op, "args": args})).and_then(|_| out.flush()).map_err(|e| e.to_string())?;
        drop(out);
        hear.recv().map_err(|e| e.to_string())?
    });

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Forge")
            .with_app_id("forge")
            .with_icon(egui::IconData { rgba: ICON.to_vec(), width: 64, height: 64 })
            .with_inner_size([1100.0, 740.0])
            .with_min_inner_size([760.0, 520.0]),
        ..Default::default()
    };
    eframe::run_native("Forge", options, Box::new(move |cc| {
        let (theme, accent) = read_look();
        set_choice(theme, accent);
        motion::init(motion::Level::Full);
        probe_os_theme(Some(&cc.egui_ctx));
        apply(&cc.egui_ctx);
        let ctx = cc.egui_ctx.clone();
        let app = App::new(&cc.egui_ctx, ask, crate::choose::system(cc));
        let link = app.link.clone();
        std::thread::spawn(move || {
            for line in std::io::stdin().lock().lines().map_while(Result::ok) {
                let Ok(mut said) = serde_json::from_str::<Value>(&line) else { continue };
                if said["show"] == true {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                    ctx.request_repaint();
                } else if said["approvals"].is_array() {
                    link.asked(said["approvals"].take());
                } else if let Some(tell) = said["id"].as_u64().and_then(|id| waiting.lock().unwrap_or_else(|e| e.into_inner()).remove(&id)) {
                    tell.send(match said["error"].as_str() { Some(e) => Err(e.into()), None => Ok(said["ok"].take()) }).ok();
                }
            }
            // The other half of Forge is gone, so nothing here could work any more.
            std::process::exit(0);
        });
        Ok(Box::new(app))
    }))?;
    // Requests still out hold threads; the work itself goes on in the other half.
    std::process::exit(0);
}
