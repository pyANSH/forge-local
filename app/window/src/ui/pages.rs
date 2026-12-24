//! Projects, devices and settings.

use super::data::{Activity, Bypass, Project, Running, ago, clock, short};
use super::dialog::{Extra, What, choose, pick, pre, row};
use super::*;
use crate::command::Can;

/// The top of a page: what it is at the left, what can be done at the right.
pub fn header(ui: &mut egui::Ui, title: &str, badges: &[(&str, Tone)], sub: &str, buttons: impl FnOnce(&mut egui::Ui)) {
    let t = tok();
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), if sub.is_empty() { 40.0 } else { 52.0 }), egui::Sense::hover());
    let right = at_right(ui, r, "header", buttons);
    let said = std::iter::once(title).chain(badges.iter().map(|b| b.0)).collect::<Vec<_>>().join(", ");
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &said));
    let y = if sub.is_empty() { r.center().y } else { r.top() + 15.0 };
    let end = text::put(ui.painter(), pos2(r.left(), y), egui::Align2::LEFT_CENTER, title, font(Type::Title), t.text1, right - r.left() - 120.0 * badges.len() as f32 - 16.0);
    let mut x = end.right() + 12.0;
    for (words, tone) in badges {
        if right - x > 40.0 {
            x = badge_at_max(ui.painter(), pos2(x, y - 10.0), words, *tone, right - x - 24.0).right() + 6.0;
        }
    }
    if !sub.is_empty() {
        text::put(ui.painter(), pos2(r.left(), r.top() + 42.0), egui::Align2::LEFT_CENTER, sub, regular(12.5), t.text2, right - r.left() - 16.0);
    }
    ui.add_space(16.0);
}

/// Puts things at the right end of `r`, a place already taken in `ui`. Returns where they begin.
pub fn at_right(ui: &mut egui::Ui, r: egui::Rect, id: impl egui::AsIdSalt, add: impl FnOnce(&mut egui::Ui)) -> f32 {
    let mut inside = ui.new_child(egui::UiBuilder::new().id_salt(id).max_rect(r).layout(egui::Layout::right_to_left(egui::Align::Center)));
    add(&mut inside);
    inside.min_rect().left()
}

pub fn a_card(ui: &mut egui::Ui, title: &str, sub: &str, add: impl FnOnce(&mut egui::Ui)) {
    card_fit(ui, |ui| {
        if !title.is_empty() {
            section(ui, title, Some(sub).filter(|s| !s.is_empty()));
        }
        add(ui);
    });
    ui.add_space(CARD_GAP);
}

pub fn problem(app: &App, ui: &mut egui::Ui, title: &str, words: &str, yes: &str) -> bool {
    problem_with(app, ui, title, words, &[yes]).is_some()
}

/// Answers which of the buttons was pressed.
pub fn problem_with(app: &App, ui: &mut egui::Ui, title: &str, words: &str, buttons: &[&str]) -> Option<usize> {
    let mut clicked = None;
    callout(Tone::Bad).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(rt(title, Type::Name, tok().text1));
        ui.add_space(6.0);
        pre(app, ui, words);
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            for (i, words) in buttons.iter().enumerate() {
                if button(ui, words, if i == 0 && buttons.len() > 1 { Kind::Primary } else { Kind::Secondary }, Size::Sm).clicked() {
                    clicked = Some(i);
                }
            }
        });
    });
    ui.add_space(CARD_GAP);
    clicked
}

pub fn doing(app: &App, ui: &mut egui::Ui, title: &str, lines: &[String]) {
    card_fit(ui, |ui| {
        ui.horizontal(|ui| {
            spinner(ui, 14.0, tok().accent);
            ui.label(rt(title, Type::Heading, tok().text1));
        });
        ui.add_space(8.0);
        pre(app, ui, &if lines.is_empty() { "One moment".into() } else { lines.join("\n") });
    });
    ui.add_space(CARD_GAP);
}

/// A page that can scroll, which starts at its top.
pub fn scroll(app: &mut App, ui: &mut egui::Ui, id: &str, add: impl FnOnce(&mut App, &mut egui::Ui)) {
    let top = std::mem::take(&mut app.to_top);
    ui.push_id(id, |ui| {
        page_scroll(ui, |ui| {
            if top {
                ui.scroll_to_rect(egui::Rect::from_min_size(ui.cursor().min, vec2(1.0, 1.0)), Some(egui::Align::TOP));
            }
            add(app, ui);
            ui.add_space(12.0);
        })
    });
}

// projects ----------------------------------------------------------------------------------------------------------------

pub fn projects(app: &mut App, ui: &mut egui::Ui) {
    let (overview, trouble, older, adding) = {
        let s = app.link.get();
        let adding = s.jobs.get(&(app.at.computer.clone(), String::new())).map(|j| j.lines.clone());
        (s.overview.clone(), s.trouble.clone(), s.older.first().cloned(), adding)
    };
    let all = overview.as_ref().map(|o| &o.projects[..]).unwrap_or_default();
    let running: Vec<&Project> = all.iter().filter(|p| p.running.is_some()).collect();
    let sub = match (&overview, &trouble) {
        (_, Some(_)) => String::new(),
        (None, _) => "Looking…".into(),
        _ if all.is_empty() => String::new(),
        _ => format!("{} {} · {} running", all.len(), if all.len() == 1 { "project" } else { "projects" }, running.len()),
    };
    header(ui, "Projects", &[], &sub, |ui| {
        if trouble.is_none() && !all.is_empty() {
            if btn(ui, Some(icon_plus), "Add project", Kind::Primary, Size::Md, adding.is_none(), false).clicked() {
                folders(app, String::new());
            }
            if adding.is_none() && button(ui, "Clean up", Kind::Secondary, Size::Md).on_hover_text("Free disk space").clicked() {
                clean(app, None);
            }
            if running.len() > 1 && button(ui, "Stop all", Kind::Secondary, Size::Md).clicked() {
                for p in &running {
                    app.work(&p.project, "stop", json!({}), |_, _| {});
                }
            }
        }
    });
    if let Some(trouble) = &trouble {
        if problem(app, ui, "Can't show the projects", trouble, "Try again") {
            app.link.look_again();
        }
        return;
    }
    if all.len() > 5 {
        tall_row(ui, |ui| {
            let mut now = usize::from(app.only_running);
            if choose(ui, "show", "Show", &[("All".into(), Some(all.len())), ("Running".into(), Some(running.len()))], &mut now) {
                app.only_running = now == 1;
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if !ui.ctx().egui_wants_keyboard_input() && app.free() && ui.input(|i| i.key_pressed(egui::Key::Slash)) {
                    app.find_now = true;
                }
                let r = search_input(ui, &mut app.find, "Search", 200.0, &mut app.find_now);
                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, "Search projects"));
            });
        });
        ui.add_space(12.0);
    }
    scroll(app, ui, "projects", |app, ui| {
        let Some(overview) = &overview else { return skeleton_rows(ui, 4, 52.0) };
        for p in &overview.problems {
            callout(Tone::Bad).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(rt(p, Type::Body, tok().text1));
            });
            ui.add_space(12.0);
        }
        if let Some(lines) = &adding {
            doing(app, ui, "Working…", lines);
        }
        if let Some(from) = older {
            a_card(ui, &format!("An older Forge is inside {from}"), "Move its projects, variables and data here, so this computer has one Forge. \"forge\" in its terminal will then be this one.", |ui| {
                if button(ui, "Move them here", Kind::Primary, Size::Md).clicked() {
                    app.link.get().older.clear();
                    app.link.toast("Moving…", true);
                    app.away(move |link, _| {
                        let moved: Vec<String> = (link.ask)(None, "move_from_wsl", json!({"distribution": from})).and_then(read).inspect_err(|_| link.get().older.push(from))?;
                        link.toast(format!("Moved {}", moved.join(", ")), true);
                        link.look_again();
                        Ok(())
                    });
                }
            });
        }
        if all.is_empty() {
            if adding.is_none() && empty_state(ui, icon_folder, "Add your first project", "Choose its folder. Forge finds the apps in it, and runs the databases they need in Docker.", Some("Choose a folder")) {
                folders(app, String::new());
            }
            return;
        }
        let find = app.find.to_lowercase();
        let mut shown: Vec<&Project> = all.iter().filter(|p| all.len() <= 5 || ((!app.only_running || p.running.is_some()) && p.project.to_lowercase().contains(&find))).collect();
        shown.sort_by_key(|p| p.running.is_none());
        if shown.is_empty() {
            ui.label(rt("No project matches.", Type::Body, tok().text2));
        }
        ui.spacing_mut().item_spacing.y = 8.0;
        for p in shown {
            project_row(app, ui, p);
        }
    });
}

fn project_row(app: &mut App, ui: &mut egui::Ui, p: &Project) {
    let t = tok();
    let busy = app.busy(&p.project);
    let state = if busy { "starting" } else { p.state() };
    let r = list_row(ui, egui::Id::unique(("project", &p.project)), 52.0, false, (state == "crashed").then_some(t.bad_soft));
    r.resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("{}, {state}", p.project)));
    let mut open = r.resp.clicked();
    let (rect, y) = (r.rect, r.rect.center().y);
    let right = at_right(ui, rect.shrink2(vec2(8.0, 0.0)), &p.project, |ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            if busy {
                btn(ui, None, "Working…", Kind::Secondary, Size::Md, true, true);
            } else if p.running.is_some() {
                if button(ui, "Stop", Kind::Secondary, Size::Md).clicked() {
                    app.work(&p.project, "stop", json!({}), |_, _| {});
                }
                if state == "crashed" {
                    open |= button(ui, "See why", Kind::DangerSoft, Size::Md).clicked();
                } else if button_icon(ui, icon_external, "Open", Kind::Secondary, Size::Md).clicked() {
                    open_front(app, &p.project);
                }
            } else if let Some(env) = p.next() {
                if button_icon(ui, icon_play, &format!("Start {}", text::cut(env, 18)), Kind::Secondary, Size::Md).clicked() {
                    app.start(&p.project, env, p.is_protected(env), false);
                }
            } else {
                open |= button(ui, "Choose environment", Kind::Secondary, Size::Md).clicked();
            }
        });

    let paint = ui.painter().clone();
    status_dot(&paint, pos2(rect.left() + 20.0, y), state, None, ui.input(|i| i.time) as f32);
    let mut x = rect.left() + 38.0;
    let wide = rect.width() > 720.0;
    let apps = if wide { (rect.left() + rect.width() * 0.46).min(right - 160.0) } else { right };
    x = text::put(&paint, pos2(x, y), egui::Align2::LEFT_CENTER, &p.project, font(Type::Name), t.text1, apps - x - 12.0).right() + 10.0;
    if let Some(Running { env, .. }) = &p.running
        && apps - x > 60.0
    {
        x = badge_at_max(&paint, pos2(x, y - 10.0), env, if p.is_protected(env) { Tone::Bad } else { Tone::Ok }, apps - x - 30.0).right() + 10.0;
    }
    if apps - x > 60.0 {
        text::put(&paint, pos2(x, y), egui::Align2::LEFT_CENTER, &short(&p.folder), regular(12.5), t.text3, apps - x - 16.0);
    }
    if wide {
        let mut x = apps;
        for (i, a) in p.apps.iter().enumerate() {
            let g = paint.layout_no_wrap(a.app.clone(), regular(12.5), t.text2);
            if x + g.size().x + 40.0 > right {
                paint.text(pos2(x, y), egui::Align2::LEFT_CENTER, format!("+{}", p.apps.len() - i), regular(12.5), t.text3);
                break;
            }
            paint.circle_filled(pos2(x + 3.0, y), 3.0, tone_of(if p.running.is_none() { "stopped" } else if a.up { "running" } else { "crashed" }));
            let w = g.size().x;
            paint.galley(pos2(x + 12.0, y - g.size().y / 2.0), g, t.text2);
            x += w + 26.0;
        }
    }
    if open {
        app.open_project(&p.project);
    }
}

fn open_front(app: &App, project: &str) {
    let project = project.to_string();
    app.away(move |link, computer| {
        let status: Status = (link.ask)(computer.as_deref(), "status", json!({"project": project})).and_then(read)?;
        let front = status.front().map(|a| (a.app.clone(), a.address.clone()));
        link.then(move |app| match front {
            Some((name, address)) => app.open_app(&project, &name, address.as_deref()),
            None => app.open_project(&project),
        });
        Ok(())
    });
}

/// Choosing the folder of a new project, on the computer it is on.
pub fn folders(app: &mut App, path: String) {
    #[derive(serde::Deserialize)]
    struct Here {
        path: String,
        parent: Option<String>,
        folders: Vec<String>,
    }
    app.away(move |link, computer| {
        let here: Here = (link.ask)(computer.as_deref(), "folders", json!({"path": path})).and_then(read)?;
        link.then(move |app| {
            // Another question may have come up in the meantime.
            if app.dialog.as_ref().is_some_and(|d| !d.is_folders()) {
                return;
            }
            let (top, now) = (path.is_empty(), here.path.clone());
            let act = move |app: &mut App, a: dialog::Answers| {
                let chosen = a.get("path");
                if ["https://", "http://", "ssh://", "git@"].iter().any(|s| chosen.starts_with(s)) {
                    return look_in(app, json!({"address": chosen}));
                }
                if chosen != now || top { folders(app, chosen) } else { look_in(app, json!({"path": chosen})) }
            };
            let title = if top { "Where is the project?" } else { "Choose the project's folder" };
            app.dialog = Some(Dialog::new(title, if top { "Go there" } else { "Use this folder" }, act).wide().extra(Extra::Folders { parent: here.parent, folders: here.folders, top }).field("path", "Folder, or a git address to clone", What::Text, &here.path).needed());
        });
        Ok(())
    });
}

/// A longer request that belongs to no project's page: an error becomes a message.
fn aside(link: &Link, computer: &Option<String>, op: &str, args: Value) -> Result<Value, String> {
    let end = link.work(computer.clone(), "", op, args);
    link.get().jobs.remove(&(computer.clone(), String::new()));
    end
}

/// Looks which projects are in a folder, or clones an address first. The user chooses, then they are added.
fn look_in(app: &mut App, what: Value) {
    app.away(move |link, computer| {
        let looked = match aside(link, &computer, "look_in", what.clone()) {
            // A Forge from before this one is on that computer.
            Err(e) if e.contains("unknown request") && what["path"].is_string() => {
                let one = data::Found { name: String::new(), path: what["path"].as_str().unwrap_or_default().into(), apps: vec![], env_files: vec![], known: None };
                link.then(move |app| add(app, vec![(one, None)], None));
                return Ok(());
            }
            other => read::<data::Looked>(other?)?,
        };
        let new: Vec<data::Found> = looked.found.iter().filter(|f| f.known.is_none()).cloned().collect();
        if let ([one], []) = (&looked.found[..], &new[..]) {
            let name = one.known.clone().unwrap_or_default();
            link.toast(format!("{name} is in Forge already"), true);
            link.then(move |app| app.open_project(&name));
            return Ok(());
        }
        if new.is_empty() {
            return Err(if looked.found.is_empty() { format!("No app was found in {}. An agent can describe it in a forge.toml file.", short(&looked.path)) } else { "All projects in there are in Forge already.".into() });
        }
        link.then(move |app| choose_projects(app, new));
        Ok(())
    });
}

fn choose_projects(app: &mut App, found: Vec<data::Found>) {
    let files: Vec<String> = found.iter().flat_map(|f| f.env_files.iter().map(|e| if found.len() == 1 { e.clone() } else { format!("{}/{e}", f.name) })).collect();
    if found.len() == 1 && files.is_empty() {
        return add(app, found.into_iter().map(|f| (f, None)).collect(), Some(false));
    }
    let one = found.len() == 1;
    let (title, text) = if one { (format!("Add {}", found[0].name), format!("Apps: {}", found[0].apps.join(", "))) } else { (format!("{} projects are in there", found.len()), "Choose the ones you want in Forge. Nothing is started.".to_string()) };
    let all = found.clone();
    let mut d = Dialog::new(title, "Add", move |app, a| {
        let chosen: Vec<_> = all.into_iter().filter(|f| one || a.on(&f.path)).map(|f| (f, None)).collect();
        if chosen.is_empty() { app.link.toast("No project was chosen, so nothing was added.", false) } else { add(app, chosen, Some(a.on("env files"))) }
    })
    .text(text);
    if !one {
        for f in &found {
            d = d.field(&f.path, format!("{}  ({})", f.name, text::cut(&f.apps.join(", "), 60)), What::Check, "");
        }
    }
    if !files.is_empty() {
        let (some, more) = (files.iter().take(4).cloned().collect::<Vec<_>>().join(", "), files.len().saturating_sub(4));
        d = d.field("env files", format!("Take over the variables in {some}{}", if more > 0 { format!(" and {more} more") } else { String::new() }), What::Check, "yes");
    }
    app.dialog = Some(d);
}

/// One after the other. `env_files`: None for a Forge that doesn't know about them.
fn add(app: &mut App, mut projects: Vec<(data::Found, Option<Vec<String>>)>, env_files: Option<bool>) {
    app.away(move |link, computer| {
        let (mut last, mut added) = (String::new(), 0);
        while !projects.is_empty() {
            let (f, apps) = projects.remove(0);
            let mut args = json!({"path": f.path, "apps": apps});
            if let Some(yes) = env_files {
                args["env_files"] = json!(yes);
            }
            match aside(link, &computer, if env_files.is_some() { "import" } else { "add" }, args) {
                Ok(done) => {
                    last = done["project"].as_str().unwrap_or_default().to_string();
                    added += 1;
                }
                Err(e) => {
                    let Some((names, _)) = e.split_once("apps found: ").and_then(|(_, rest)| rest.split_once(". Choose")) else {
                        if projects.is_empty() && added == 0 {
                            return Err(e);
                        }
                        link.toast(format!("{}: {e}", f.name), false);
                        continue;
                    };
                    let names: Vec<String> = names.split(", ").map(String::from).collect();
                    link.then(move |app| {
                        let all = names.clone();
                        let mut d = Dialog::new(if f.name.is_empty() { "Which apps?".into() } else { format!("Which apps of {}?", f.name) }, "Add", move |app, a| {
                            let chosen: Vec<String> = all.into_iter().filter(|n| a.on(n)).collect();
                            if chosen.is_empty() {
                                app.link.toast("No app was chosen, so nothing was added.", false);
                            } else {
                                projects.insert(0, (f, Some(chosen)));
                            }
                            if !projects.is_empty() {
                                add(app, projects, env_files);
                            }
                        })
                        .text("There are many in this folder. Choose the ones you want to run.");
                        for n in &names {
                            d = d.field(n, n, What::Check, "");
                        }
                        app.dialog = Some(d);
                    });
                    return Ok(());
                }
            }
        }
        if added > 1 {
            link.toast(format!("{added} projects were added"), true);
        } else if added == 1 {
            link.then(move |app| app.open_project(&last));
        }
        Ok(())
    });
}

/// Shows what can be made again and deletes what the user chooses. `of`: one project, or everything.
pub fn clean(app: &mut App, of: Option<&str>) {
    let of = of.map(String::from);
    app.link.toast("Measuring…", true);
    app.away(move |link, computer| {
        let look = aside(link, &computer, "clean_look", json!({"of": of})).map_err(|e| if e.contains("unknown request") { "Update Forge on that computer first.".to_string() } else { e })?;
        let items: Vec<data::Item> = read(look)?;
        if items.is_empty() {
            link.toast("There is nothing to clean up", true);
            return Ok(());
        }
        // One line for each project when it is about all of them.
        let mut lines: Vec<(String, Vec<data::Item>)> = Vec::new();
        for i in items {
            let words = match (&of, i.usual) {
                (None, true) if i.project.is_empty() => "Packages of former projects".to_string(),
                (None, true) => i.project.clone(),
                _ => format!("{}{}  ({})", if of.is_none() && !i.project.is_empty() { format!("{}: ", i.project) } else { String::new() }, i.name, i.about),
            };
            match lines.iter_mut().find(|(w, _)| *w == words) {
                Some((_, all)) => all.push(i),
                None => lines.push((words, vec![i])),
            }
        }
        let bytes = |all: &[data::Item]| all.iter().map(|i| i.bytes).sum::<u64>();
        lines.sort_by_key(|(_, all)| (!all[0].usual, std::cmp::Reverse(bytes(all))));
        link.then(move |app| {
            let total = bytes(&lines.iter().filter(|(_, all)| all[0].usual).flat_map(|(_, all)| all.clone()).collect::<Vec<_>>());
            let known = lines.clone();
            let mut d = Dialog::new(format!("{} can be freed", data::size(total)), "Delete", move |app, a| {
                let chosen: Vec<data::Item> = known.into_iter().enumerate().filter(|(n, _)| a.on(&n.to_string())).flat_map(|(_, (_, all))| all).collect();
                let ids: Vec<String> = chosen.iter().map(|i| i.id.clone()).collect();
                if ids.is_empty() {
                    app.link.toast("Nothing was chosen, so nothing was deleted.", false);
                } else if chosen.iter().all(|i| i.usual) {
                    delete(app, of, ids, None);
                } else {
                    app.dialog = Some(Dialog::typed("delete", "Some of it can't be made again", "Files with keys or databases, or the data of former projects, are among what you chose.", "Delete for good", move |app, word| delete(app, of, ids, Some(word))).danger());
                }
            })
            .wide()
            .text("Packages, build output and caches. They come back at the next start. Code, .env files and the databases of your projects stay.");
            for (n, (words, all)) in lines.iter().enumerate() {
                d = d.field(&n.to_string(), format!("{}  {words}", data::size(bytes(all))), What::Check, if all[0].usual { "yes" } else { "" });
            }
            app.dialog = Some(d);
        });
        Ok(())
    });
}

fn delete(app: &mut App, of: Option<String>, ids: Vec<String>, confirm: Option<String>) {
    app.link.toast("Deleting…", true);
    app.away(move |link, computer| {
        let end = aside(link, &computer, "clean", json!({"of": of, "ids": ids, "confirm": confirm}))?;
        link.toast(format!("{} freed", end["freed"].as_str().unwrap_or_default()), true);
        for kept in end["kept"].as_array().into_iter().flatten().filter_map(Value::as_str) {
            link.toast(kept, false);
        }
        link.look_again();
        Ok(())
    });
}

// devices: always about this computer itself ----------------------------------------------------------------------------------

pub fn devices(app: &mut App, ui: &mut egui::Ui) {
    header(ui, "Devices", &[], "", |_| {});
    let (devices, computers) = {
        let s = app.link.get();
        (s.devices.clone(), s.computers.clone())
    };
    // An own switch: its change is asked, and what is shown comes back from the engine.
    let set = |app: &App, op: &'static str, on: bool| {
        app.away(move |link, _| {
            let said = (link.ask)(None, op, json!({"on": on}));
            link.then(|app| app.load_devices());
            said.map(|_| ())
        })
    };
    scroll(app, ui, "devices", |app, ui| {
        if let Some(d) = &devices {
            a_card(ui, "Let my devices control this computer", "Phones and other computers that you pair can start, stop and open your projects. They connect directly and encrypted, on Tailscale or your home Wi-Fi, never over the internet at large.", |ui| {
                let mut on = d.on;
                if switch(ui, &mut on, "On") {
                    set(app, "device_access", on);
                }
                if !d.on {
                    return;
                }
                if let Some(mut home) = d.home {
                    let router = d.router.as_ref().map(|r| format!(" (router {r})")).unwrap_or_default();
                    if switch(ui, &mut home, &format!("The network I'm on now is my home network{router}")) {
                        set(app, "home", home);
                    }
                }
                ui.add_space(4.0);
                ui.label(rt(if d.addresses.is_empty() { "This computer is on no network now.".into() } else { format!("Reachable at {}", d.addresses.join(" and ")) }, Type::Caption, tok().text2));
                ui.add_space(8.0);
                if button(ui, "Pair a device", Kind::Primary, Size::Md).clicked() {
                    offer(app);
                }
            });
            if !d.devices.is_empty() {
                a_card(ui, "Paired devices", "", |ui| {
                    for (i, x) in d.devices.iter().enumerate() {
                        row(ui, i, None, &x.name, &[], &format!("last seen {}", ago(x.seen)), |ui| {
                            if button(ui, "Remove", Kind::DangerSoft, Size::Sm).clicked() {
                                let (key, name) = (x.key.clone(), x.name.clone());
                                app.away(move |link, _| {
                                    (link.ask)(None, "remove_device", json!({"key": key}))?;
                                    link.toast(format!("{name} can't reach this computer any more"), true);
                                    link.then(|app| app.load_devices());
                                    Ok(())
                                });
                            }
                        });
                    }
                });
            }
        } else {
            skeleton_rows(ui, 2, 80.0);
        }
        a_card(ui, "Other computers you control from here", "", |ui| {
            for (i, c) in computers.computers.iter().enumerate() {
                let sub = if c.sync { "What runs there opens here by itself, at the same ports" } else { "Its apps open here only when you press Open" };
                row(ui, i, None, &c.name, &[], sub, |ui| {
                    if button(ui, "Forget", Kind::Secondary, Size::Sm).clicked() {
                        let key = c.key.clone();
                        if app.at.computer.as_ref() == Some(&key) {
                            app.at.computer = None;
                        }
                        app.away(move |link, _| {
                            (link.ask)(None, "forget", json!({"key": key}))?;
                            reload_computers(link);
                            Ok(())
                        });
                    }
                    if button(ui, if c.sync { "Don't sync ports" } else { "Sync ports" }, Kind::Secondary, Size::Sm).clicked() {
                        let (key, on) = (c.key.clone(), !c.sync);
                        app.away(move |link, _| {
                            (link.ask)(None, "sync", json!({"key": key, "on": on}))?;
                            reload_computers(link);
                            Ok(())
                        });
                    }
                });
            }
            ui.add_space(4.0);
            if button(ui, "Add a computer", Kind::Secondary, Size::Md).clicked() {
                app.dialog = Some(
                    Dialog::new("Add a computer", "Pair", |app, a| {
                        app.away(move |link, _| {
                            let key = (link.ask)(None, "pair", json!({"code": a.get("code")}))?;
                            reload_computers(link);
                            link.toast("Paired", true);
                            link.then(move |app| {
                                app.at.computer = key.as_str().map(String::from);
                                app.go(Page::Projects);
                            });
                            Ok(())
                        });
                    })
                    .text("On that computer: Forge, Devices, \"Pair a device\", then copy the code.")
                    .field("code", "Code", What::Text, "")
                    .needed(),
                );
            }
        });
    });
}

fn offer(app: &App) {
    app.away(|link, _| {
        let mut code = (link.ask)(None, "offer", json!({}))?;
        let rows: Vec<String> = read(code["rows"].take())?;
        let text = code["text"].as_str().unwrap_or_default().to_string();
        link.then(move |app| app.dialog = Some(Dialog::say("Pair a device", "Done", Extra::Code { rows, text }).text("In Forge on the phone, choose \"Scan the code\". On another computer: Devices, \"Add a computer\", and paste the text. It works once, for ten minutes. Whoever has it can control this computer.")));
        Ok(())
    });
}

/// A switch with its words after it.
pub fn switch(ui: &mut egui::Ui, on: &mut bool, words: &str) -> bool {
    ui.horizontal(|ui| {
        let r = toggle(ui, on, "");
        r.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, *on, words));
        ui.add_space(4.0);
        ui.add(egui::Label::new(rt(words, Type::Body, tok().text1)).wrap());
        r.changed()
    })
    .inner
}

// settings ------------------------------------------------------------------------------------------------------------------

pub fn settings(app: &mut App, ui: &mut egui::Ui) {
    header(ui, "Settings", &[], "", |_| {});
    let (settings, version, limits, asking, bypass, activity) = {
        let s = app.link.get();
        let asking = s.jobs.get(&(None, String::new())).is_some_and(|j| j.op == "orbit_connect" && j.error.is_none());
        (s.settings.clone(), s.overview.as_ref().map(|o| o.version.clone()).unwrap_or_default(), s.limits.clone(), asking, s.bypass.clone(), s.activity.clone())
    };
    scroll(app, ui, "settings", |app, ui| {
        a_card(ui, "Look", "", |ui| {
            let (theme, accent) = choice();
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(14.0, 14.0);
                for c in std::iter::once(Choice::System).chain(ThemeId::ALL.map(Choice::Fixed)) {
                    let ctx = ui.ctx().clone();
                    let r = theme_tile(ui, &ctx, c, c == theme);
                    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, c == theme, c.label()));
                    if r.clicked() {
                        keep_look(c, accent);
                    }
                }
            });
            ui.add_space(12.0);
            tall_row(ui, |ui| {
                ui.label(rt("Accent color", Type::Label, tok().text1));
                ui.add_space(8.0);
                for a in Accent::ALL {
                    let r = accent_swatch(ui, a, a == accent);
                    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, a == accent, a.label()));
                    if r.clicked() {
                        keep_look(theme, a);
                    }
                }
                ui.label(rt(accent.label(), Type::Caption, tok().text2));
            });
        });
        let Some(s) = settings else { return skeleton_rows(ui, 2, 80.0) };
        if s.windows {
            a_card(ui, "Where projects run", "Forge is installed once, here on Windows. It uses the Docker of the place you choose.", |ui| {
                let mut choices = vec![(String::new(), "Where their files are (WSL and Windows both)".to_string())];
                choices.extend(s.distributions.iter().map(|d| (format!("wsl:{d}"), format!("Always in WSL: {d}"))));
                choices.push(("windows".into(), "Always in Windows (needs Docker Desktop)".into()));
                let mut place = s.run_in.clone();
                if pick(ui, egui::Id::unique("run-in"), "Where projects run", &choices, &mut place) {
                    app.away(move |link, _| {
                        let said = (link.ask)(None, "run_in", json!({"place": place})).and_then(|_| match place.strip_prefix("wsl:") {
                            Some(d) => (link.ask)(None, "connect_wsl", json!({"distribution": d})),
                            None => Ok(Value::Null),
                        });
                        link.then(|app| app.load_settings());
                        said?;
                        link.toast("Saved. It counts for projects you add from now on.", true);
                        Ok(())
                    });
                }
            });
            if !s.distributions.is_empty() {
                a_card(ui, "In a WSL terminal", "Makes the command \"forge\" there, also for coding agents, this same Forge.", |ui| {
                    ui.horizontal_wrapped(|ui| {
                        for d in s.distributions.clone() {
                            if button(ui, &format!("Set up {d}"), Kind::Secondary, Size::Md).clicked() {
                                app.away(move |link, _| {
                                    (link.ask)(None, "connect_wsl", json!({"distribution": d}))?;
                                    link.toast(format!("\"forge\" in {d} is this Forge now"), true);
                                    Ok(())
                                });
                            }
                        }
                    });
                });
            }
        }
        // What is on the PATH of a paired computer is changed there.
        if app.at.computer.is_none() {
            command_card(app, ui);
        }
        if let Some(l) = limits {
            limits_card(app, ui, &l, asking);
        }
        a_card(ui, "Coding agents", "They can start projects and read logs, but see variable names only. When a command needs you, it asks here and on paired devices.", |ui| {
            const COMMAND: &str = "claude mcp add forge -- forge mcp";
            pre(app, ui, COMMAND);
            ui.add_space(8.0);
            if button(ui, "Copy", Kind::Secondary, Size::Sm).clicked() {
                app.copy(COMMAND);
            }
            if let Some(b) = &bypass {
                ui.add_space(12.0);
                bypass_row(app, ui, b);
            }
        });
        if let Some(all) = activity {
            activity_card(ui, &all);
        }
        ui.label(rt(format!("Forge {version}. Values are sealed with a key in the {}.", s.key_place), Type::Caption, tok().text2));
    });
}

/// Whether `forge` works in a terminal of this computer, and a way to have it there or not.
fn command_card(app: &mut App, ui: &mut egui::Ui) {
    let said = app.link.get().command.clone();
    a_card(ui, "Terminal command", "Everything the window does, as the command \"forge\", also for coding agents and scripts.", |ui| {
        let Some(c) = said else { return row(ui, 0, Some("starting"), "Looking for \"forge\"", &[], "In the folders a new terminal looks in.", |_| {}) };
        row(ui, 0, Some(if c.works { "running" } else { "stopped" }), &c.title, &[], &c.about, |ui| {
            if c.can == Some(Can::Add) && button(ui, "Add to PATH", Kind::Secondary, Size::Sm).clicked() {
                app.command(Some(true));
            }
            if c.can == Some(Can::Remove) && button(ui, "Remove", Kind::DangerSoft, Size::Sm).clicked() {
                app.command(Some(false));
            }
        });
    });
}

/// How much heavy work gets, and when it is held to that.
fn limits_card(app: &mut App, ui: &mut egui::Ui, l: &data::Limits, asking: bool) {
    a_card(ui, "Limits", "Heavy work, like builds and test runs, gets less while the computer saves power or you are gaming. Everything else runs as it always does.", |ui| {
        let caps = data::Caps { cpus: l.limits.cpus, memory: l.limits.memory.clone() };
        let now = match l.now() {
            Some(why) => format!("Limited now: {why}."),
            None => "Not limited now.".into(),
        };
        row(ui, 0, None, &caps.said(), &[], &now, |ui| {
            if button(ui, "Change", Kind::Secondary, Size::Sm).clicked() {
                let all = l.limits.clone();
                app.dialog = Some(
                    Dialog::new("Limits", "Save", move |app, a| {
                        let cpus = a.get("cpus").replace(',', ".").parse::<f64>().unwrap_or(f64::NAN);
                        set_limits(app, json!({"cpus": cpus, "memory": a.get("memory"), "power_saver": all.power_saver, "gaming": all.gaming}));
                    })
                    .text("For every project without limits of its own.")
                    .field("cpus", "CPUs, for example 2 or 1.5", What::Text, &caps.cpus.to_string())
                    .needed()
                    .field("memory", "Memory, for example 2g or 512m", What::Text, &caps.memory)
                    .needed(),
                );
            }
        });
        ui.add_space(8.0);
        let mut saver = l.limits.power_saver;
        let power = if l.power_saver { "When power saver is on (it is now)" } else { "When power saver is on" };
        if switch(ui, &mut saver, power) {
            set_limits(app, json!({"cpus": l.limits.cpus, "memory": l.limits.memory, "power_saver": saver, "gaming": l.limits.gaming}));
        }
        ui.add_space(4.0);
        let mut gaming = l.limits.gaming;
        let game = match l.gaming {
            Some(true) => "When Orbit gaming mode is on (it is now)",
            _ => "When Orbit gaming mode is on",
        };
        if switch(ui, &mut gaming, game) {
            set_limits(app, json!({"cpus": l.limits.cpus, "memory": l.limits.memory, "power_saver": l.limits.power_saver, "gaming": gaming}));
        }
        ui.add_space(8.0);
        let (orbit, sub) = match (l.orbit_connected, asking) {
            (_, true) => ("Orbit: waiting for your yes", "Allow Forge in Orbit: on its island, or in Settings, Extensions."),
            (true, _) => ("Orbit: connected", "Orbit tells Forge when you are gaming."),
            (false, _) => ("Orbit: not connected", "Without it, gaming is not known, and nothing is limited for it."),
        };
        row(ui, 1, Some(if asking { "starting" } else if l.orbit_connected { "running" } else { "stopped" }), orbit, &[], sub, |ui| {
            if asking {
                return;
            }
            if l.orbit_connected {
                if button(ui, "Forget", Kind::DangerSoft, Size::Sm).clicked() {
                    app.change("orbit_forget", json!({}), "Orbit is forgotten");
                }
            } else if button(ui, "Connect", Kind::Secondary, Size::Sm).clicked() {
                app.away(|link, _| {
                    let end = link.work(None, "", "orbit_connect", json!({}));
                    link.get().jobs.remove(&(None, String::new()));
                    end?;
                    link.toast("Orbit is connected", true);
                    Ok(())
                });
            }
        });
    });
}

/// To the computer on screen, as the limits shown are.
fn set_limits(app: &App, limits: Value) {
    app.away(move |link, computer| {
        (link.ask)(computer.as_deref(), "limits_set", json!({"limits": limits}))?;
        link.toast("Saved", true);
        link.look_again();
        Ok(())
    });
}

// bypass mode ---------------------------------------------------------------------------------------------------------------

/// What bypass mode lets agents do, and what it never lets them.
const LIFTS: &str = "For that time, agents may:\n\u{2022} run risky commands, buttons and set-up steps (push, undo, delete, deploy)\n\u{2022} press in environments connected to real services\n\u{2022} run commands they wrote with the environment's variables, when they ask to run them";
const NEVER: &str = "It never lifts:\n\u{2022} protected environments: their name is still typed by a person\n\u{2022} migrations and seeds: still only on local databases\n\u{2022} public links: still closed to real data\n\u{2022} secret values: agents still see variable names only";

fn bypass_row(app: &mut App, ui: &mut egui::Ui, b: &Bypass) {
    let (state, sub) = match b.until() {
        Some(until) => ("starting", format!("On until {until}. Agents may do what otherwise waits for you; it ends by itself.")),
        None => ("stopped", "For a while you choose, agents may do what otherwise waits for you to press it.".into()),
    };
    row(ui, 0, Some(state), "Agents: bypass mode", &[], &sub, |ui| {
        if b.on {
            if button(ui, "End now", Kind::DangerSoft, Size::Sm).clicked() {
                set_bypass(app, None);
            }
        } else if button(ui, "Turn on", Kind::Secondary, Size::Sm).clicked() {
            bypass_confirm(app);
        }
    });
}

/// For how long, after what it lifts and what it never lifts.
pub fn bypass_confirm(app: &mut App) {
    let lengths = [("60", "1 hour"), ("240", "4 hours"), ("1440", "24 hours")].map(|(m, w)| (m.to_string(), w.to_string())).to_vec();
    app.dialog = Some(
        Dialog::new("Turn on bypass mode?", "Turn on", |app, a| set_bypass(app, a.get("minutes").parse().ok()))
            .text(format!("{LIFTS}\n\n{NEVER}\n\nA command that has the variables can print them, so turn it on for agents you trust with them. Everything it lets through is listed under Activity."))
            .field("minutes", "For how long", What::Pick(lengths), "60")
            .danger()
            .wide(),
    );
}

/// Across every page while bypass mode is on.
pub fn bypass_banner(app: &mut App, ui: &mut egui::Ui) {
    let Some(until) = app.link.get().bypass.as_ref().and_then(Bypass::until) else { return };
    callout(Tone::Warn).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.label(rt(format!("Bypass mode for agents, until {until}"), Type::Name, tok().text1));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if button(ui, "End now", Kind::Secondary, Size::Sm).clicked() {
                    set_bypass(app, None);
                }
            });
        });
    });
    ui.add_space(12.0);
}

/// On for `minutes`, or off, on the computer on screen.
fn set_bypass(app: &App, minutes: Option<u64>) {
    app.away(move |link, computer| {
        let now: Bypass = (link.ask)(computer.as_deref(), "bypass_set", json!({"minutes": minutes})).and_then(data::read)?;
        let said = match now.until() {
            Some(until) => format!("Bypass mode is on until {until}"),
            None => "Bypass mode is off".into(),
        };
        link.get().bypass = Some(now);
        link.toast(said, true);
        link.look_again();
        Ok(())
    });
}

/// What bypass mode let through, the newest first.
fn activity_card(ui: &mut egui::Ui, all: &[Activity]) {
    a_card(ui, "Activity", "What agents did in bypass mode, and when it was turned on or off.", |ui| {
        if all.is_empty() {
            ui.label(rt("Nothing yet.", Type::Body, tok().text2));
            return;
        }
        let id = egui::Id::unique("all-activity");
        let every = ui.data(|d| d.get_temp::<bool>(id).unwrap_or(false));
        for (i, a) in all.iter().take(if every { all.len() } else { 8 }).enumerate() {
            if i > 0 {
                ui.add_space(6.0);
            }
            let place = if a.project.is_empty() { String::new() } else { format!(" · {}", a.project) };
            ui.label(rt(format!("{}{place}", clock(a.at)), Type::Caption, tok().text2));
            ui.add(egui::Label::new(rt(&a.what, Type::Body, tok().text1)).wrap());
        }
        if all.len() > 8 && !every {
            ui.add_space(8.0);
            if button(ui, &format!("Show all {}", all.len()), Kind::Ghost, Size::Sm).clicked() {
                ui.data_mut(|d| d.insert_temp(id, true));
            }
        }
    });
}
