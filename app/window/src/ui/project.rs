//! One project: its tabs and its environments.

use super::data::{Button, Env, Info, Status, Step, short};
use super::dialog::{Answers, Extra, What, choose, pick, pre, row};
use super::pages::{a_card, doing, header, problem, problem_with, scroll, switch};
use super::*;

const TABS: [(Tab, &str); 5] = [(Tab::Overview, "Overview"), (Tab::Logs, "Logs"), (Tab::Environments, "Environments"), (Tab::Sharing, "Sharing"), (Tab::About, "About")];
const EVERY: &str = "*";

fn crumb(ui: &mut egui::Ui, words: &str) -> bool {
    let clicked = button(ui, words, Kind::Ghost, Size::Sm).clicked();
    ui.add_space(8.0);
    clicked
}

pub fn page(app: &mut App, ui: &mut egui::Ui) {
    let name = app.at.project.clone();
    let (detail, log, trouble, job, last) = {
        let s = app.link.get();
        let job = s.jobs.get(&(app.at.computer.clone(), name.clone())).map(|j| (j.op.clone(), j.lines.clone(), j.error.clone()));
        let last = s.overview.as_ref().and_then(|o| o.projects.iter().find(|p| p.project == name)?.last_env.clone());
        (s.detail.clone(), s.log.clone(), s.trouble.clone(), job, last)
    };
    if crumb(ui, "‹  Projects") {
        return app.go(Page::Projects);
    }
    if let Some(trouble) = trouble {
        header(ui, &name, None, "", |_| {});
        if problem(app, ui, "Can't show this project", &trouble, "Try again") {
            app.link.look_again();
        }
        return;
    }
    let Some(detail) = detail else {
        header(ui, &name, None, "Looking…", |_| {});
        return skeleton_rows(ui, 3, 60.0);
    };
    let (info, status) = &*detail;
    let running = status.running();
    let known = |env: Option<&str>| info.envs.iter().find(|e| Some(e.env.as_str()) == env);
    let chosen = known(app.at.pick.as_deref()).or(known(running)).or(known(last.as_deref())).or(info.envs.first());
    let front = running.and(status.front());
    let broken = running.is_some() && status.apps.iter().any(|a| a.problem.is_some());
    let busy = job.as_ref().is_some_and(|j| j.2.is_none());

    let badge = match running {
        _ if busy => ("Working", Tone::Warn),
        Some(_) if broken => ("Has a problem", Tone::Bad),
        Some(_) => ("Running", Tone::Ok),
        None => ("Stopped", Tone::Neutral),
    };
    let sub = [running.unwrap_or_default(), &short(&info.folder)].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ");
    header(ui, &name, Some(badge), &sub, |ui| {
        if busy {
            return;
        }
        if let Some(env) = running {
            if button_icon(ui, icon_stop, "Stop", Kind::Secondary, Size::Md).clicked() {
                app.work(&name, "stop", json!({}), |_, _| {});
            }
            if button_icon(ui, icon_restart, "Restart", Kind::Secondary, Size::Md).clicked() {
                app.start(&name, env, known(Some(env)).is_some_and(|e| e.protected), true);
            }
            if let Some(a) = front
                && button_icon(ui, icon_external, "Open", Kind::Primary, Size::Md).clicked()
            {
                app.open_app(&name, &a.app, a.address.as_deref());
            }
        } else if let Some(e) = chosen
            && button_icon(ui, icon_play, &format!("Start {}", text::cut(&e.env, 24)), Kind::Primary, Size::Md).clicked()
        {
            app.start(&name, &e.env, e.protected, false);
        }
    });

    let tabs = TABS.map(|(_, words)| (words, false));
    if let (_, Some(i)) = tab_bar(ui, egui::Id::unique("tabs"), &tabs, TABS.iter().position(|(t, _)| *t == app.at.tab)) {
        (app.at.tab, app.at.env, app.to_top) = (TABS[i].0, None, true);
    }
    ui.add_space(12.0);
    if app.at.tab == Tab::Logs && job.is_none() {
        return logs(app, ui, status, log.as_deref());
    }
    scroll(app, ui, "project", |app, ui| {
        if let Some((op, lines, error)) = &job {
            if let Some(error) = error {
                match problem_with(app, ui, "That didn't work", error, &["Let an agent fix it", "Close"]) {
                    Some(0) => agent(app, &name, running.or(chosen.map(|e| e.env.as_str())), Some(error)),
                    Some(_) => {
                        app.link.get().jobs.remove(&(app.at.computer.clone(), name.clone()));
                    }
                    None => {}
                }
            } else {
                doing(app, ui, match op.as_str() {
                    "start" => "Starting…",
                    "stop" => "Stopping…",
                    "press" => "Running…",
                    "seed" => "Filling the database…",
                    "share" => "Sharing…",
                    "login" => "Signing in…",
                    "init" => "Setting up…",
                    "save" => "Saving…",
                    "restore" => "Going back…",
                    _ => "Working…",
                }, lines);
                if op == "press" && button_icon(ui, icon_stop, "Stop this", Kind::Secondary, Size::Sm).clicked() {
                    app.change("press_stop", json!({"project": name}), "Stopping it");
                }
                if op == "press" {
                    ui.add_space(12.0);
                }
            }
        }
        match app.at.tab {
            Tab::Overview => overview(app, ui, info, status, chosen),
            Tab::Environments => match app.at.env.as_ref().and_then(|env| known(Some(env))) {
                Some(e) => environment(app, ui, info, e, running == Some(&e.env)),
                None => environments(app, ui, info, running),
            },
            Tab::Sharing => sharing(app, ui, info, status),
            Tab::About => about(app, ui, info),
            // Shown above, at its own height, once nothing else is going on.
            Tab::Logs => {}
        }
    });
}

fn overview(app: &mut App, ui: &mut egui::Ui, info: &Info, status: &Status, chosen: Option<&Env>) {
    let running = status.running();
    let run_of = |app: &str| info.apps.iter().find(|a| a.app == app).map_or("", |a| a.now.as_deref().unwrap_or(&a.run));
    let now = running.and_then(|r| info.envs.iter().find(|e| e.env == r)).or(chosen);
    let can = !app.busy(&info.project);
    let start_one = |app: &mut App, ui: &mut egui::Ui, one: &str| {
        if let Some(e) = now.filter(|_| can)
            && button_icon(ui, icon_play, "Start", Kind::Secondary, Size::Sm).on_hover_text(format!("Starts only {one}")).clicked()
        {
            app.press(&info.project, "start", json!({"env": e.env, "only": [one]}), e.protected);
        }
    };
    let see = |app: &mut App, part: &str| (app.at.tab, app.at.part) = (Tab::Logs, Some(part.into()));
    a_card(ui, "Apps", "", |ui| {
        if running.is_none() {
            for (i, a) in info.apps.iter().enumerate() {
                row(ui, i, Some("stopped"), &a.app, &[], &a.run, |ui| start_one(app, ui, &a.app));
            }
            return;
        }
        for (i, a) in status.apps.iter().enumerate() {
            let (dot, tone) = match (a.state.as_str(), &a.problem) {
                (_, Some(_)) => ("crashed", Tone::Bad),
                ("running", _) => ("running", Tone::Ok),
                ("starting", _) => ("starting", Tone::Warn),
                _ => ("crashed", Tone::Warn),
            };
            let place = if app.at.computer.is_none() { a.address.as_deref().map(|a| a.trim_start_matches("http://")) } else { a.here.as_deref() };
            let sub = place.into_iter().chain(Some(run_of(&a.app)).filter(|r| !r.is_empty())).collect::<Vec<_>>().join(" · ");
            row(ui, i, Some(dot), &a.app, &[(&a.state, tone)], &sub, |ui| {
                if button(ui, "Logs", Kind::Secondary, Size::Sm).clicked() {
                    see(app, &a.app);
                }
                if a.address.is_some() && button_icon(ui, icon_external, "Open", Kind::Secondary, Size::Sm).clicked() {
                    app.open_app(&info.project, &a.app, a.address.as_deref());
                }
            });
            if let Some(problem) = &a.problem {
                ui.push_id(&a.app, |ui| pre(app, ui, problem));
                ui.add_space(8.0);
                if button(ui, "Let an agent fix it", Kind::Primary, Size::Sm).clicked() {
                    agent(app, &info.project, running, Some(&format!("{} stopped with an error:\n{problem}", a.app)));
                }
                ui.add_space(8.0);
            }
        }
        if app.at.computer.is_some() && status.apps.iter().any(|a| a.here.is_some()) {
            ui.add_space(4.0);
            ui.label(rt("Open on this computer at these addresses. Only this computer can open them.", Type::Caption, tok().text2));
            if button(ui, "Close them here", Kind::Secondary, Size::Sm).clicked() {
                app.change("close_here", json!({"project": info.project}), "Closed here until you press Open. The project keeps running.");
            }
            ui.add_space(6.0);
        }
        // A group runs without the others.
        for (i, a) in info.apps.iter().filter(|a| !status.apps.iter().any(|s| s.app == a.app)).enumerate() {
            row(ui, status.apps.len() + i, Some("stopped"), &a.app, &[], &a.run, |ui| start_one(app, ui, &a.app));
        }
    });
    if let Some(all) = &info.buttons {
        buttons(app, ui, info, all, now, can);
    }
    if running.is_some() && !status.services.is_empty() {
        a_card(ui, "Databases and services", "", |ui| {
            for (i, s) in status.services.iter().enumerate() {
                let (service, rest) = s.split_once(": ").unwrap_or((s, ""));
                row(ui, i, Some(if rest.contains("stopped") { "crashed" } else { "running" }), service, &[], rest, |ui| {
                    if !rest.contains("tunnel") && button(ui, "Logs", Kind::Secondary, Size::Sm).clicked() {
                        see(app, service);
                    }
                });
            }
        });
    }
    let sub = if chosen.is_some() { "Which set of variables the project runs with." } else { "An environment is a set of variables with a name you choose. One without variables runs everything on this computer." };
    a_card(ui, "Environment", sub, |ui| {
        if let Some(e) = chosen {
            let mut now = info.envs.iter().position(|x| x.env == e.env).unwrap_or(0);
            let list: Vec<(String, Option<usize>)> = info.envs.iter().map(|e| (e.env.clone(), None)).collect();
            if choose(ui, "env", "Environment", &list, &mut now) {
                app.at.pick = Some(info.envs[now].env.clone());
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if e.protected {
                    badge(ui, "Protected", Tone::Bad);
                }
                ui.label(rt(e.summary(), Type::Caption, tok().text2));
            });
            ui.add_space(8.0);
        }
        ui.horizontal(|ui| {
            if let Some(e) = chosen {
                if running.is_some_and(|r| r != e.env) && !app.busy(&info.project) && button(ui, &format!("Switch to {}", text::cut(&e.env, 24)), Kind::Primary, Size::Md).clicked() {
                    app.start(&info.project, &e.env, e.protected, false);
                }
                if button(ui, "Variables", Kind::Secondary, Size::Md).clicked() {
                    edit(app, &e.env);
                }
            }
            if button_icon(ui, icon_plus, "New environment", if chosen.is_some() { Kind::Ghost } else { Kind::Primary }, Size::Md).clicked() {
                new_environment(app, &info.project);
            }
        });
    });
    for n in &status.notes {
        ui.label(rt(n, Type::Caption, tok().text2));
        ui.add_space(6.0);
    }
}

/// Everything that takes one press: what an agent or a person set up, then the scripts as they are.
fn buttons(app: &mut App, ui: &mut egui::Ui, info: &Info, all: &[Button], env: Option<&Env>, can: bool) {
    let t = tok();
    a_card(ui, "Buttons", "Start a server, a group or a command with one press.", |ui| {
        for (i, b) in all.iter().enumerate() {
            let starts = b.command.is_none();
            let does = b.does();
            let sub = if b.about.is_empty() { does.clone() } else { format!("{} · {does}", b.about) };
            let by: &[(&str, Tone)] = if b.agent { &[("Made for you", Tone::Neutral)] } else { &[] };
            row(ui, i, None, &b.name, by, &sub, |ui| {
                if button(ui, "Edit", Kind::Ghost, Size::Sm).clicked() {
                    button_dialog(app, info, b, true);
                }
                if let Some(e) = env.filter(|_| can)
                    && button_icon(ui, icon_play, if starts { "Start" } else { "Run" }, Kind::Primary, Size::Sm).on_hover_text(&does).clicked()
                {
                    app.press(&info.project, "press", json!({"env": e.env, "name": b.name}), e.protected);
                }
            });
        }
        if all.is_empty() {
            ui.label(rt("None yet. An agent can read the project and make the ones you need, or make one yourself.", Type::Body, t.text2));
        }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if button(ui, "Let an agent set them up", if all.is_empty() { Kind::Primary } else { Kind::Secondary }, Size::Md).clicked() {
                agent(app, &info.project, env.map(|e| e.env.as_str()), None);
            }
            if button_icon(ui, icon_plus, "New start button", Kind::Ghost, Size::Md).clicked() {
                button_dialog(app, info, &Button { start: info.apps.iter().map(|a| a.app.clone()).collect(), ..Default::default() }, false);
            }
            if button_icon(ui, icon_plus, "New command button", Kind::Ghost, Size::Md).clicked() {
                button_dialog(app, info, &Button { app: info.apps.first().map(|a| a.app.clone()), command: Some(String::new()), ..Default::default() }, false);
            }
        });
        for a in info.apps.iter().filter(|a| !a.scripts.is_empty()) {
            ui.add_space(12.0);
            ui.label(rt(format!("Scripts of {}", a.app), Type::Caption, t.text2));
            ui.add_space(2.0);
            ui.push_id(&a.app, |ui| ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                for s in &a.scripts {
                    let r = ui.add_enabled(can && env.is_some(), egui::Button::new(egui::RichText::new(&s.name).font(egui::FontId::monospace(12.0)).color(t.text1)).fill(t.surface3).corner_radius(6.0));
                    let hint = format!("{} {}\n{}", if s.serves { "Starts" } else { "Runs once in" }, a.app, s.text);
                    if let Some(e) = env
                        && r.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(hint).clicked()
                    {
                        let args = json!({"env": e.env, "app": a.app, "script": s.name});
                        if s.careful && !e.protected {
                            let project = info.project.clone();
                            app.dialog = Some(Dialog::new(format!("Run {}?", s.name), "Run it", move |app, _| app.press(&project, "press", args, false)).text(format!("It may change something that can't be undone. In {} with {}, it runs:\n{}", a.app, e.env, s.text)));
                        } else {
                            app.press(&info.project, "press", args, e.protected);
                        }
                    }
                }
            }));
        }
        if env.is_none() {
            ui.add_space(8.0);
            ui.label(rt("Create an environment first, below.", Type::Caption, t.text2));
        }
    });
}

fn button_dialog(app: &mut App, info: &Info, b: &Button, old: bool) {
    let (project, was, runs) = (info.project.clone(), b.name.clone(), b.command.is_some());
    let apps: Vec<String> = info.apps.iter().map(|a| a.app.clone()).collect();
    let gone = json!({"project": project, "name": was});
    let all = apps.clone();
    let save = move |app: &mut App, a: Answers| {
        let made = if runs {
            json!({"about": a.get("about"), "app": a.get("app"), "command": a.get("command")})
        } else {
            let start: Vec<&String> = all.iter().filter(|x| a.on(&format!("start {x}"))).collect();
            let commands: serde_json::Map<String, Value> = start.iter().map(|x| ((*x).clone(), a.get(&format!("with {x}")))).filter(|(_, c)| !c.is_empty()).map(|(x, c)| (x, json!(c))).collect();
            json!({"about": a.get("about"), "start": start, "commands": commands})
        };
        app.change("button_set", json!({"project": project, "name": a.get("name"), "button": made, "instead_of": old.then_some(was)}), "Saved");
    };
    let text = match (runs, b.agent) {
        (true, true) => "An agent wrote this command, so it runs without your secrets. When you save it here it becomes yours and gets them.",
        (true, false) => "It runs once and ends, with the code and variables of the app.",
        _ => "These apps start together. What runs already keeps running.",
    };
    let title = if old { format!("Edit {}", b.name) } else { "New button".into() };
    let mut d = Dialog::new(title, "Save", save).text(text).field("name", "Name", What::Text, &b.name).needed().field("about", "What it does (optional)", What::Text, &b.about);
    if runs {
        let pick = apps.iter().map(|a| (a.clone(), a.clone())).collect();
        d = d.field("app", "In", What::Pick(pick), b.app.as_deref().unwrap_or_default()).field("command", "Command, for example npm run build", What::Text, b.command.as_deref().unwrap_or_default()).needed();
    } else {
        for a in &info.apps {
            d = d.field(&format!("start {}", a.app), format!("Start {}", a.app), What::Check, if b.start.contains(&a.app) { "yes" } else { "" });
            d = d.field(&format!("with {}", a.app), format!("Command for {}, when it isn't {}", a.app, a.run), What::Text, b.commands.get(&a.app).map_or("", |c| c));
        }
    }
    if old {
        d = d.extra(Extra::Instead("Delete this button", Box::new(move |app, _| app.change("button_remove", gone, "Deleted"))));
    }
    app.dialog = Some(d);
}

/// Hands an error, or the setting up of the buttons, to Claude Code or T3 Code.
fn agent(app: &mut App, project: &str, env: Option<&str>, error: Option<&str>) {
    let args = json!({"project": project, "env": env, "error": error});
    let fix = error.is_some();
    app.link.toast("Looking for your agents…", true);
    app.away(move |link, computer| {
        let found: Vec<String> = data::read((link.ask)(computer.as_deref(), "agents", args.clone())?)?;
        let mut choices: Vec<(String, String)> = [("claude", "Claude Code, in a terminal"), ("t3", "T3 Code, in a new thread")].into_iter().filter(|(a, _)| found.iter().any(|f| f == a)).map(|(a, w)| (a.into(), w.into())).collect();
        choices.push(("copy".into(), "Another agent: copy what to ask".into()));
        let first = choices[0].0.clone();
        link.then(move |app| {
            app.dialog = Some(
                Dialog::new(if fix { "Let an agent fix it" } else { "Let an agent set it up" }, "Go", move |app, a| {
                    app.away(move |link, computer| {
                        let mut args = args;
                        (args["with"], args["note"]) = (json!(a.get("with")), json!(a.get("note")));
                        let answer = (link.ask)(computer.as_deref(), "agent", args)?;
                        if let Some(text) = answer["text"].as_str() {
                            link.ctx.copy_text(text.into());
                        }
                        link.toast(answer["said"].as_str().unwrap_or("Copied. Paste it into your agent."), true);
                        Ok(())
                    });
                })
                .text(if fix { "It gets the error and this project's folder, never your values, and works with Forge until it runs." } else { "It reads the project, then makes buttons for its servers, groups and commands, and tries them." })
                .field("with", "With", What::Pick(choices), &first)
                .field("note", "Anything it should know (optional)", What::Text, ""),
            );
        });
        Ok(())
    });
}

fn edit(app: &mut App, env: &str) {
    (app.at.tab, app.at.env, app.to_top) = (Tab::Environments, Some(env.into()), true);
}

fn logs(app: &mut App, ui: &mut egui::Ui, status: &Status, log: Option<&str>) {
    let t = tok();
    if status.running().is_none() {
        return a_card(ui, "", "", |ui| {
            ui.label(rt("Start the project to see its logs.", Type::Body, t.text2));
        });
    }
    let parts = status.parts();
    let mut now = parts.iter().position(|p| Some(p) == app.at.part.as_ref()).unwrap_or(0);
    tall_row(ui, |ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ghost(ui, "Copy").clicked() {
                app.copy(log.unwrap_or_default());
            }
            let mut errors = usize::from(app.at.errors);
            if segmented(ui, egui::Id::unique("lines"), &[("Everything", None), ("Only errors", None)], &mut errors) {
                app.at.errors = errors == 1;
            }
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                let list: Vec<(String, Option<usize>)> = parts.iter().map(|p| (p.clone(), None)).collect();
                if choose(ui, "part", "Part", &list, &mut now) {
                    app.at.part = parts.get(now).cloned();
                }
            });
        });
    });
    ui.add_space(12.0);
    egui::Frame::new().fill(t.surface1).stroke(egui::Stroke::new(1.0, t.card_edge)).corner_radius(12.0).inner_margin(egui::Margin::symmetric(14, 12)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.set_height(ui.available_height() - 12.0);
        // It stays at the newest line, unless someone scrolled up to read.
        egui::ScrollArea::vertical().id_salt(("log", now, app.at.errors)).auto_shrink(false).stick_to_bottom(true).show(ui, |ui| {
            let mut words = log.unwrap_or("Looking…");
            ui.add(egui::TextEdit::multiline(&mut words).font(egui::FontId::monospace(12.0)).text_color(t.text2).frame(egui::Frame::NONE).margin(egui::Margin::ZERO).desired_width(f32::INFINITY));
        });
    });
}

fn environments(app: &mut App, ui: &mut egui::Ui, info: &Info, running: Option<&str>) {
    let busy = app.busy(&info.project);
    a_card(ui, "Environments", "A set of variables with a name you choose. One without variables runs everything on this computer.", |ui| {
        for (i, e) in info.envs.iter().enumerate() {
            let live = running == Some(&e.env);
            let mut badges = vec![];
            if live {
                badges.push(("Running", Tone::Ok));
            }
            if e.protected {
                badges.push(("Protected", Tone::Bad));
            }
            let n = e.variables.len();
            row(ui, i, Some(if live { "running" } else { "stopped" }), &e.env, &badges, &format!("{n} {} · {}", if n == 1 { "variable" } else { "variables" }, e.summary()), |ui| {
                if !live && !busy && button(ui, if running.is_some() { "Switch" } else { "Start" }, Kind::Secondary, Size::Sm).clicked() {
                    app.start(&info.project, &e.env, e.protected, false);
                }
                if button(ui, "Edit", Kind::Secondary, Size::Sm).clicked() {
                    edit(app, &e.env);
                }
            });
        }
        ui.add_space(8.0);
        if button_icon(ui, icon_plus, "New environment", Kind::Primary, Size::Md).clicked() {
            new_environment(app, &info.project);
        }
    });
}

fn new_environment(app: &mut App, project: &str) {
    let project = project.to_string();
    app.dialog = Some(
        Dialog::new("New environment", "Create", move |app, a| {
            app.away(move |link, computer| {
                let (env, text) = (a.get("env"), a.raw("text"));
                (link.ask)(computer.as_deref(), "env_add", json!({"project": project, "env": env}))?;
                link.look_again();
                if text.trim().is_empty() {
                    return Ok(());
                }
                let said = (link.ask)(computer.as_deref(), "env_import", json!({"project": project, "env": env, "text": text}))?;
                link.toast(said.as_str().unwrap_or("Saved"), true);
                link.look_again();
                Ok(())
            });
        })
        .field("env", "Name, for example demo or client-a", What::Text, "")
        .needed()
        .field("text", "Its .env file (optional)", What::Long, ""),
    );
}

fn environment(app: &mut App, ui: &mut egui::Ui, info: &Info, e: &Env, live: bool) {
    let t = tok();
    if crumb(ui, &format!("‹  Environments / {}", e.env)) {
        app.at.env = None;
        return;
    }
    let (project, env) = (info.project.clone(), e.env.clone());
    let saved = if live { "Saved. Restart to use it." } else { "Saved" };
    let with = |more: Value| {
        let mut all = json!({"project": info.project, "env": e.env});
        if let (Some(all), Value::Object(more)) = (all.as_object_mut(), more) {
            all.extend(more);
        }
        all
    };
    let places: Vec<(String, String)> = std::iter::once((EVERY.to_string(), "Every app".to_string())).chain(info.apps.iter().map(|a| (a.app.clone(), a.app.clone()))).collect();

    a_card(ui, "Variables", "", |ui| {
        if e.variables.is_empty() {
            ui.label(rt("None yet. The apps use their example values and local services.", Type::Body, t.text2));
        }
        for (place, words) in &places {
            let names: Vec<&str> = e.variables.iter().filter(|v| v.app == *place).map(|v| v.name.as_str()).collect();
            if names.is_empty() {
                continue;
            }
            ui.label(rt(words, Type::Caption, t.text2));
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                for name in names {
                    let r = ui.add(egui::Button::new(egui::RichText::new(name).font(egui::FontId::monospace(12.0)).color(t.text1)).fill(t.surface3).corner_radius(6.0));
                    if r.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text("Replace or delete").clicked() {
                        set_variable(app, with(json!({"app": place, "name": name})), Some(name), &places, saved);
                    }
                }
            });
            ui.add_space(6.0);
        }
        ui.add_space(4.0);
        ui.label(rt("Values are sealed. Forge never shows them again, also not here.", Type::Caption, t.text2));
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if button_icon(ui, icon_plus, "Add one", Kind::Primary, Size::Md).clicked() {
                set_variable(app, with(json!({})), None, &places, saved);
            }
            if button(ui, "Paste a .env file", Kind::Secondary, Size::Md).clicked() {
                let args = with(json!({}));
                app.dialog = Some(
                    Dialog::new("Paste a .env file", "Save", move |app, a| {
                        app.away(move |link, computer| {
                            let mut args = args;
                            (args["app"], args["text"]) = (json!(a.raw("app")), json!(a.raw("text")));
                            let said = (link.ask)(computer.as_deref(), "env_import", args)?;
                            link.toast(said.as_str().unwrap_or("Saved"), true);
                            link.look_again();
                            Ok(())
                        });
                    })
                    .field("app", "For", What::Pick(places.clone()), EVERY)
                    .field("text", "Content", What::Long, "")
                    .needed(),
                );
            }
        });
    });

    if !e.services.is_empty() {
        a_card(ui, "Services", "Automatic: local, unless the variables lead somewhere else.", |ui| {
            let choices = [("auto", "Automatic"), ("local", "Always local"), ("remote", "Always remote")].map(|(v, w)| (v.to_string(), w.to_string()));
            for (i, s) in e.services.iter().enumerate() {
                row(ui, i, None, &s.service, &[], &s.place, |ui| {
                    let mut place = if s.chosen { s.place.clone() } else { "auto".into() };
                    if pick(ui, egui::Id::unique(("service", &s.service)), &format!("Where {} runs", s.service), &choices, &mut place) {
                        app.change("env_service", with(json!({"service": s.service, "place": place})), saved);
                    }
                });
            }
        });
    }

    a_card(ui, "Local data", "", |ui| {
        ui.horizontal(|ui| {
            if live && button(ui, if e.seed.is_some() { "Fill it again" } else { "Fill the database" }, Kind::Secondary, Size::Md).clicked() {
                seed(app, info, e);
            }
            if button(ui, "Save a restore point", Kind::Secondary, Size::Md).clicked() {
                let (project, env) = (project.clone(), env.clone());
                app.dialog = Some(
                    Dialog::new("Save a restore point", "Save", move |app, a| app.work(&project, "save", json!({"env": env, "name": a.get("name")}), |app, _| app.link.toast("Saved", true)))
                        .text(if live { "The project stops while its data is copied." } else { "" })
                        .field("name", "Name, for example before-import", What::Text, "")
                        .needed(),
                );
            }
        });
        if let Some(s) = &e.seed {
            ui.add_space(6.0);
            ui.label(rt(format!("Fills it with {} in {}", s.command, s.app), Type::Caption, t.text2));
        }
        for (i, p) in e.points.iter().enumerate() {
            row(ui, i, None, p, &[], "", |ui| {
                if button(ui, "Go back to it", Kind::Secondary, Size::Sm).clicked() {
                    let (project, env, point) = (project.clone(), env.clone(), p.clone());
                    let text = format!("The current local data of {env} is replaced. The project stops.");
                    app.dialog = Some(
                        Dialog::typed(&e.env, &format!("Go back to {p}"), &text, "Replace", move |app, name| {
                            app.work(&project, "restore", json!({"env": env, "name": point, "confirm": name}), |app, _| app.link.toast("Restored", true));
                        })
                        .danger(),
                    );
                }
            });
        }
    });

    a_card(ui, "Real AWS account", "", |ui| {
        let words = match &e.aws {
            Some(aws) => format!("Uses the AWS profile {aws} ({}){}.", e.region.as_deref().unwrap_or("us-east-1"), if e.tunnels.is_empty() { String::new() } else { format!(", with tunnels {}", e.tunnels.join(", ")) }),
            None => "Off. Only needed when the apps talk to a real AWS account.".into(),
        };
        ui.label(rt(words, Type::Body, t.text2));
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if button(ui, "Change", Kind::Secondary, Size::Md).clicked() {
                let args = with(json!({}));
                app.dialog = Some(
                    Dialog::new("Real AWS account", "Save", move |app, a| {
                        let mut args = args;
                        (args["profile"], args["region"]) = (json!(a.get("profile")), json!(a.get("region")));
                        app.change("env_aws", args, saved);
                    })
                    .text("A profile of the AWS command line on that computer. Leave it empty to use none.")
                    .field("profile", "Profile", What::Text, e.aws.as_deref().unwrap_or_default())
                    .field("region", "Region", What::Text, e.region.as_deref().unwrap_or("us-east-1")),
                );
            }
            if e.aws.is_some() && button(ui, "Sign in", Kind::Secondary, Size::Md).clicked() {
                app.work(&project, "login", json!({"env": env}), |app, _| app.link.toast("Signed in", true));
            }
        });
    });

    a_card(ui, "Name, protection, delete", "", |ui| {
        let mut on = e.protected;
        if switch(ui, &mut on, "Protected: only a person can start it, and it is never shared") {
            if on {
                app.change("env_protect", with(json!({"on": true})), "Saved");
            } else {
                let args = with(json!({"on": false}));
                app.dialog = Some(Dialog::typed(&e.env, &format!("Unprotect {}", e.env), "It will start and share without asking.", "Unprotect", move |app, name| {
                    let mut args = args;
                    args["confirm"] = json!(name);
                    app.change("env_protect", args, "Saved");
                }).danger());
            }
        }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if button(ui, "Rename", Kind::Secondary, Size::Md).clicked() {
                let args = with(json!({}));
                app.dialog = Some(
                    Dialog::new("Rename", "Rename", move |app, a| {
                        app.away(move |link, computer| {
                            let (mut args, to) = (args, a.get("to"));
                            args["to"] = json!(to);
                            (link.ask)(computer.as_deref(), "env_rename", args)?;
                            link.then(move |app| if app.at.env.is_some() { app.at.env = Some(to) });
                            Ok(())
                        });
                    })
                    .field("to", "New name", What::Text, &e.env)
                    .needed(),
                );
            }
            if button(ui, "Delete", Kind::DangerSoft, Size::Md).clicked() {
                let args = with(json!({}));
                app.dialog = Some(
                    Dialog::typed(&e.env, &format!("Delete {}", e.env), "Its variables, local data and restore points are deleted for good.", "Delete", move |app, name| {
                        app.away(move |link, computer| {
                            let mut args = args;
                            args["confirm"] = json!(name);
                            (link.ask)(computer.as_deref(), "env_remove", args)?;
                            link.then(|app| app.at.env = None);
                            Ok(())
                        });
                    })
                    .danger(),
                );
            }
        });
    });
}

/// Adds a variable, or replaces or deletes the one called `name`.
fn set_variable(app: &mut App, args: Value, name: Option<&str>, places: &[(String, String)], saved: &'static str) {
    let gone = args.clone();
    let save = move |app: &mut App, a: Answers| {
        let mut args = args;
        for key in ["name", "app"] {
            if args[key].is_null() {
                args[key] = json!(a.get(key));
            }
        }
        args["value"] = json!(a.raw("value"));
        app.change("env_set", args, saved);
    };
    app.dialog = Some(match name {
        Some(name) => Dialog::new(format!("Replace {name}"), "Save", save).extra(Extra::Instead("Delete this variable", Box::new(move |app, _| app.change("env_unset", gone, "Deleted")))),
        None => Dialog::new("Add a variable", "Save", save).field("name", "Name", What::Text, "").needed().field("app", "For", What::Pick(places.to_vec()), EVERY),
    }.field("value", "Value", What::Secret, ""));
}

fn seed(app: &mut App, info: &Info, e: &Env) {
    let apps: Vec<(String, String)> = info.apps.iter().map(|a| (a.app.clone(), a.app.clone())).collect();
    let (at, command) = match &e.seed {
        Some(s) => (s.app.clone(), s.command.clone()),
        None => (apps.first().map(|a| a.0.clone()).unwrap_or_default(), "npm run seed".into()),
    };
    let (project, env, protected) = (info.project.clone(), e.env.clone(), e.protected);
    app.dialog = Some(
        Dialog::new("Fill the local database", "Run", move |app, a| {
            let run = move |app: &mut App, confirm: Option<String>| {
                app.work(&project, "seed", json!({"app": a.get("app"), "command": a.get("command"), "confirm": confirm}), |app, said| {
                    let said = said.as_str().filter(|s| !s.trim().is_empty()).unwrap_or("No output").to_string();
                    app.dialog = Some(Dialog::say("Done", "OK", Extra::Output(said)));
                });
            };
            if protected {
                app.dialog = Some(Dialog::typed(&env, &format!("{env} is protected"), "Running a command there needs your confirmation.", "Run", move |app, name| run(app, Some(name))));
            } else {
                run(app, None);
            }
        })
        .text("Runs once now, and is remembered. It never runs on a remote database.")
        .field("app", "In", What::Pick(apps), &at)
        .field("command", "Command", What::Text, &command)
        .needed(),
    );
}

fn sharing(app: &mut App, ui: &mut egui::Ui, info: &Info, status: &Status) {
    if status.running().is_none() {
        return a_card(ui, "", "", |ui| {
            ui.label(rt("Start the project to share it.", Type::Body, tok().text2));
        });
    }
    if !status.shared.is_empty() {
        a_card(ui, "Open links", "", |ui| {
            for (i, s) in status.shared.iter().enumerate() {
                let at = s.find("http").unwrap_or(s.len());
                let link = s[at..].split_whitespace().next().unwrap_or_default();
                let more = s[at + link.len()..].trim();
                let name = s[..at].trim().trim_end_matches(':');
                row(ui, i, Some("running"), name, &[], [link, more].join(" ").trim(), |ui| {
                    if button(ui, "Copy", Kind::Secondary, Size::Sm).clicked() {
                        app.copy(link);
                    }
                    if button_icon(ui, icon_external, "Open", Kind::Secondary, Size::Sm).clicked() {
                        app.open_page(link);
                    }
                });
            }
            ui.add_space(6.0);
            if button(ui, "Stop sharing", Kind::DangerSoft, Size::Md).clicked() {
                app.work(&info.project, "unshare", json!({}), |_, _| {});
            }
        });
    }
    a_card(ui, "Share an app", "With every device in your own Tailscale network, paired or not, or with others through a link that asks for a passcode and ends on its own.", |ui| {
        for (i, a) in status.apps.iter().filter(|a| a.address.is_some()).enumerate() {
            row(ui, i, Some(if a.state == "running" { "running" } else { "crashed" }), &a.app, &[], "", |ui| {
                if button_icon(ui, icon_globe, "Share", Kind::Secondary, Size::Sm).clicked() {
                    share(app, &info.project, &a.app, status);
                }
            });
        }
    });
}

fn share(app: &mut App, project: &str, name: &str, status: &Status) {
    let others: Vec<String> = status.apps.iter().map(|a| a.app.clone()).filter(|a| a != name).collect();
    let list = |of: &[(&str, &str)]| What::Pick(of.iter().map(|(v, w)| (v.to_string(), w.to_string())).collect());
    let (project, shared, with) = (project.to_string(), name.to_string(), others.clone());
    let mut d = Dialog::new(format!("Share {name}"), "Share", move |app, a| {
        let with: Vec<&String> = with.iter().filter(|o| a.on(&format!("with {o}"))).collect();
        let args = json!({"app": shared, "public": a.get("how") == "public", "minutes": a.get("minutes").parse::<u64>().unwrap_or(60), "with": with});
        app.work(&project, "share", args, |app, links| {
            let links = links.as_array().into_iter().flatten().map(|l| (l["app"].as_str().unwrap_or_default().to_string(), l["link"].as_str().unwrap_or_default().to_string())).collect();
            app.dialog = Some(Dialog::say("Shared", "Close", Extra::Links(links)));
        });
    })
    .field("how", "With", list(&[("tailscale", "All devices in my Tailscale network"), ("public", "Anyone with the link and passcode (Cloudflare)")]), "tailscale")
    .field("minutes", "A public link ends after", list(&[("60", "1 hour"), ("240", "4 hours"), ("1440", "1 day")]), "60");
    for o in &others {
        d = d.field(&format!("with {o}"), format!("It needs {o} too"), What::Check, "yes");
    }
    app.dialog = Some(d);
}

/// What a fresh clone needs. It runs by itself; here a person sees and changes it.
fn set_up(app: &mut App, ui: &mut egui::Ui, info: &Info, steps: &[Step]) {
    a_card(ui, "After a fresh clone", "Steps that run by themselves before a start, when what they make is missing. Packages are installed anyway.", |ui| {
        for (i, s) in steps.iter().enumerate() {
            let makes = if s.makes.is_empty() { String::new() } else { format!(" · makes {}", s.makes.join(", ")) };
            let state = if s.due { ("Runs at the next start", Tone::Warn) } else { ("Done", Tone::Ok) };
            row(ui, i, None, &s.name, &[state], &format!("{} in {}{makes}", s.command, s.app), |ui| {
                if button(ui, "Edit", Kind::Ghost, Size::Sm).clicked() {
                    step_dialog(app, info, s, true);
                }
            });
        }
        if steps.is_empty() {
            ui.label(rt("None. When a fresh clone needs more than its packages, such as generated code, an agent can work out the steps.", Type::Body, tok().text2));
        }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            let env = info.envs.iter().find(|e| !e.protected);
            if button(ui, "Let an agent work it out", if steps.is_empty() { Kind::Primary } else { Kind::Secondary }, Size::Md).clicked() {
                agent(app, &info.project, env.map(|e| e.env.as_str()), None);
            }
            if button_icon(ui, icon_plus, "New step", Kind::Ghost, Size::Md).clicked() {
                step_dialog(app, info, &Step { app: info.apps.first().map(|a| a.app.clone()).unwrap_or_default(), ..Default::default() }, false);
            }
            if let Some(e) = env.filter(|_| !steps.is_empty() && !app.busy(&info.project))
                && button_icon(ui, icon_restart, "Run them all now", Kind::Ghost, Size::Md).on_hover_text(format!("Starts the project in {}", e.env)).clicked()
            {
                app.press(&info.project, "init", json!({"env": e.env}), false);
            }
        });
    });
}

fn step_dialog(app: &mut App, info: &Info, s: &Step, old: bool) {
    let (project, was) = (info.project.clone(), s.name.clone());
    let gone = json!({"project": project, "name": was});
    let list = |text: String| text.split(',').map(|t| t.trim().to_string()).filter(|t| !t.is_empty()).collect::<Vec<_>>();
    let save = move |app: &mut App, a: Answers| {
        let step = json!({"name": a.get("name"), "app": a.get("app"), "command": a.get("command"), "makes": list(a.get("makes")), "from": list(a.get("from"))});
        app.change("step_set", json!({"project": project, "step": step, "instead_of": old.then_some(was)}), "Saved");
    };
    let text = if s.agent { "An agent wrote this step, so it runs without your secrets. When you save it here it becomes yours and gets them." } else { "It runs once before a start, in the app's folder, with the app's packages." };
    let pick = info.apps.iter().map(|a| (a.app.clone(), a.app.clone())).collect();
    let mut d = Dialog::new(if old { format!("Edit {}", s.name) } else { "New step".into() }, "Save", save)
        .text(text)
        .field("name", "Name", What::Text, &s.name).needed()
        .field("app", "In", What::Pick(pick), &s.app)
        .field("command", "Command, for example npm run generate", What::Text, &s.command).needed()
        .field("makes", "Folders and files it makes, with commas between them", What::Text, &s.makes.join(", "))
        .field("from", "Files it reads: it runs again when they change (optional)", What::Text, &s.from.join(", "));
    if old {
        d = d.extra(Extra::Instead("Delete this step", Box::new(move |app, _| app.change("step_remove", gone, "Deleted"))));
    }
    app.dialog = Some(d);
}

fn about(app: &mut App, ui: &mut egui::Ui, info: &Info) {
    a_card(ui, "Folder", "", |ui| {
        ui.label(egui::RichText::new(&info.folder).font(egui::FontId::monospace(12.5)).color(tok().text1));
        ui.add_space(6.0);
        for (i, a) in info.apps.iter().enumerate() {
            let needs = if a.needs.is_empty() { String::new() } else { format!(" · needs {}", a.needs.join(", ")) };
            row(ui, i, None, &a.app, &[], &format!("{}{needs}", a.run), |_| {});
        }
        ui.add_space(8.0);
        if !app.busy(&info.project) && button_icon(ui, icon_restart, "Look for apps again", Kind::Secondary, Size::Md).clicked() {
            let apps: Vec<&String> = info.apps.iter().map(|a| &a.app).collect();
            app.work(&info.project, "add", json!({"path": info.folder, "name": info.project, "apps": apps}), |app, _| app.link.toast("Up to date", true));
        }
    });
    if let Some(steps) = &info.init {
        set_up(app, ui, info, steps);
        a_card(ui, "", "", |ui| {
            row(ui, 0, None, "Free disk space", &[], "Deletes packages, build output and caches. The next start brings them back.", |ui| {
                if !app.busy(&info.project) && button(ui, "Clean up", Kind::Secondary, Size::Sm).clicked() {
                    pages::clean(app, Some(&info.project));
                }
            });
        });
    }
    a_card(ui, "", "", |ui| {
        row(ui, 0, None, "Remove from Forge", &[], "Forge forgets the project and its variables. The folder and its code stay where they are.", |ui| {
            if button(ui, "Remove", Kind::DangerSoft, Size::Sm).clicked() {
                let project = info.project.clone();
                app.dialog = Some(
                    Dialog::typed(&info.project, &format!("Remove {}", info.project), "Forge forgets the project and deletes the variables saved for all of its environments. Its folder and local data stay.", "Remove", move |app, name| {
                        app.away(move |link, computer| {
                            (link.ask)(computer.as_deref(), "remove", json!({"project": project, "confirm": name}))?;
                            link.then(|app| app.go(Page::Projects));
                            Ok(())
                        });
                    })
                    .danger(),
                );
            }
        });
    });
}
