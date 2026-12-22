//! Projects, devices and settings.

use super::data::{Project, Running, ago, short};
use super::dialog::{Extra, What, choose, pick, pre, row};
use super::*;

/// The top of a page: what it is at the left, what can be done at the right.
pub fn header(ui: &mut egui::Ui, title: &str, badge: Option<(&str, Tone)>, sub: &str, buttons: impl FnOnce(&mut egui::Ui)) {
    let t = tok();
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), if sub.is_empty() { 40.0 } else { 52.0 }), egui::Sense::hover());
    let right = at_right(ui, r, "header", buttons);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, title));
    let y = if sub.is_empty() { r.center().y } else { r.top() + 15.0 };
    let end = text::put(ui.painter(), pos2(r.left(), y), egui::Align2::LEFT_CENTER, title, font(Type::Title), t.text1, right - r.left() - if badge.is_some() { 120.0 } else { 16.0 });
    if let Some((words, tone)) = badge {
        badge_at(ui.painter(), pos2(end.right() + 12.0, y - 10.0), words, tone);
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
    header(ui, "Projects", None, &sub, |ui| {
        if trouble.is_none() && !all.is_empty() {
            if btn(ui, Some(icon_plus), "Add project", Kind::Primary, Size::Md, adding.is_none(), false).clicked() {
                folders(app, String::new());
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
                if !ui.ctx().egui_wants_keyboard_input() && app.dialog.is_none() && ui.input(|i| i.key_pressed(egui::Key::Slash)) {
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
            doing(app, ui, "Looking for apps…", lines);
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
                if chosen != now || top { folders(app, chosen) } else { add(app, chosen, None) }
            };
            let title = if top { "Where is the project?" } else { "Choose the project's folder" };
            app.dialog = Some(Dialog::new(title, if top { "Go there" } else { "Use this folder" }, act).wide().extra(Extra::Folders { parent: here.parent, folders: here.folders, top }).field("path", "Folder", What::Text, &here.path).needed());
        });
        Ok(())
    });
}

fn add(app: &mut App, path: String, apps: Option<Vec<String>>) {
    app.away(move |link, computer| {
        let end = link.work(computer.clone(), "", "add", json!({"path": path, "apps": apps}));
        link.get().jobs.remove(&(computer, String::new()));
        match end {
            Ok(added) => {
                let name = added["project"].as_str().unwrap_or_default().to_string();
                link.then(move |app| app.open_project(&name));
                Ok(())
            }
            Err(e) => {
                let Some((names, _)) = e.split_once("apps found: ").and_then(|(_, rest)| rest.split_once(". Choose")) else { return Err(e) };
                let names: Vec<String> = names.split(", ").map(String::from).collect();
                link.then(move |app| {
                    let all = names.clone();
                    let mut d = Dialog::new("Which apps?", "Add", move |app, a| {
                        let chosen: Vec<String> = all.into_iter().filter(|n| a.on(n)).collect();
                        if chosen.is_empty() { app.link.toast("No app was chosen, so nothing was added.", false) } else { add(app, path, Some(chosen)) }
                    })
                    .text("There are many in this folder. Choose the ones you want to run.");
                    for n in &names {
                        d = d.field(n, n, What::Check, "");
                    }
                    app.dialog = Some(d);
                });
                Ok(())
            }
        }
    });
}

// devices: always about this computer itself ----------------------------------------------------------------------------------

pub fn devices(app: &mut App, ui: &mut egui::Ui) {
    header(ui, "Devices", None, "", |_| {});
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
                row(ui, i, None, &c.name, &[], "", |ui| {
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
        link.then(move |app| app.dialog = Some(Dialog::say("Pair a device", "Done", Extra::Code { rows, text }).text("In Forge on the phone, choose \"Scan the code\". It works once, for ten minutes. Whoever has it can control this computer.")));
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
    header(ui, "Settings", None, "", |_| {});
    let (settings, version) = {
        let s = app.link.get();
        (s.settings.clone(), s.overview.as_ref().map(|o| o.version.clone()).unwrap_or_default())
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
        a_card(ui, "Coding agents", "They can start projects and read logs, but see variable names only.", |ui| {
            const COMMAND: &str = "claude mcp add forge -- forge mcp";
            pre(app, ui, COMMAND);
            ui.add_space(8.0);
            if button(ui, "Copy", Kind::Secondary, Size::Sm).clicked() {
                app.copy(COMMAND);
            }
        });
        ui.label(rt(format!("Forge {version}. Values are sealed with a key in the {}.", s.key_place), Type::Caption, tok().text2));
    });
}
