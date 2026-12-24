//! One dialog for every question.

use super::*;
use std::collections::HashMap;

type Act = Box<dyn FnOnce(&mut App, Answers) + Send>;

pub struct Answers(HashMap<String, String>);
impl Answers {
    pub fn get(&self, name: &str) -> String {
        self.0.get(name).map(|v| v.trim().to_string()).unwrap_or_default()
    }
    /// Exactly as typed, for values.
    pub fn raw(&self, name: &str) -> String {
        self.0.get(name).cloned().unwrap_or_default()
    }
    /// Whether this path is still the one picked in the system's own dialog, which asked before a file is replaced.
    pub fn picked(&self, name: &str) -> bool {
        self.on(&format!("{name} picked"))
    }
    pub fn on(&self, name: &str) -> bool {
        self.0.get(name).is_some_and(|v| v == "yes")
    }
}

pub enum What {
    Text,
    Secret,
    Long,
    Pick(Vec<(String, String)>),
    Check,
}
struct Field {
    name: String,
    label: String,
    what: What,
    value: String,
    /// Only this answer, or any answer at all, lets the dialog go on.
    must: Option<String>,
    /// A button that asks the system for a file.
    file: Option<File>,
    /// What came from there.
    picked: Option<String>,
}

pub enum File {
    /// The path to save at.
    Place,
    /// The text of a file, first looked for in this folder.
    Text(String),
}

pub enum Extra {
    None,
    Output(String),
    Links(Vec<(String, String)>),
    Code { rows: Vec<String>, text: String },
    Folders { parent: Option<String>, folders: Vec<String>, top: bool },
    /// A second thing to do instead.
    Instead(&'static str, Act),
    /// "Replace all" and "Keep all", for the boxes below.
    Every,
}

pub struct Dialog {
    /// No other dialog has this number.
    nr: u64,
    title: String,
    text: String,
    fields: Vec<Field>,
    extra: Extra,
    yes: String,
    danger: bool,
    only: bool,
    wide: bool,
    act: Act,
    fresh: bool,
}

impl Dialog {
    pub fn new(title: impl Into<String>, yes: &str, act: impl FnOnce(&mut App, Answers) + Send + 'static) -> Dialog {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        Dialog { nr: NEXT.fetch_add(1, Ordering::Relaxed), title: title.into(), text: String::new(), fields: vec![], extra: Extra::None, yes: yes.into(), danger: false, only: false, wide: false, act: Box::new(act), fresh: true }
    }
    /// Says something and has one button.
    pub fn say(title: &str, yes: &str, extra: Extra) -> Dialog {
        Dialog { only: true, wide: true, ..Dialog::new(title, yes, |_, _| {}).extra(extra) }
    }
    /// For what can't be undone, and for protected environments: a person types the name.
    pub fn typed(name: &str, title: &str, text: &str, yes: &str, act: impl FnOnce(&mut App, String) + Send + 'static) -> Dialog {
        let mut d = Dialog::new(title, yes, move |app, a| act(app, a.get("name"))).text(text).field("name", format!("Type {name} to confirm"), What::Text, "");
        d.fields[0].must = Some(name.into());
        d
    }
    pub fn text(mut self, text: impl Into<String>) -> Dialog {
        self.text = text.into();
        self
    }
    pub fn field(mut self, name: &str, label: impl Into<String>, what: What, value: &str) -> Dialog {
        self.fields.push(Field { name: name.into(), label: label.into(), what, value: value.into(), must: None, file: None, picked: None });
        self
    }
    /// The last field takes only this answer.
    pub fn must(mut self, answer: &str) -> Dialog {
        if let Some(f) = self.fields.last_mut() {
            f.must = Some(answer.into());
        }
        self
    }
    /// The last field gets a button that fills it in from the system's own file dialog.
    pub fn file(mut self, file: File) -> Dialog {
        if let Some(f) = self.fields.last_mut() {
            f.file = Some(file);
        }
        self
    }
    /// The last field can't stay empty.
    pub fn needed(mut self) -> Dialog {
        if let Some(f) = self.fields.last_mut() {
            f.must = Some(String::new());
        }
        self
    }
    pub fn extra(mut self, extra: Extra) -> Dialog {
        self.extra = extra;
        self
    }
    pub fn danger(mut self) -> Dialog {
        self.danger = true;
        self
    }
    pub fn wide(mut self) -> Dialog {
        self.wide = true;
        self
    }
    pub fn nr(&self) -> u64 {
        self.nr
    }
    pub fn is_folders(&self) -> bool {
        matches!(self.extra, Extra::Folders { .. })
    }
    fn ready(&self) -> bool {
        self.fields.iter().all(|f| match f.must.as_deref() {
            None => true,
            Some("") => !f.value.trim().is_empty(),
            Some(only) => f.value.trim() == only,
        })
    }
}

enum End {
    No,
    Yes,
    Instead,
    Folder(String),
    /// Ticks every box, or none. The dialog stays.
    Every(bool),
    /// Asks the system for the file of this field. The dialog stays.
    File(usize),
}

pub fn show(app: &mut App, ctx: &egui::Context) {
    let Some(mut d) = app.dialog.take() else { return };
    let t = tok();
    let id = egui::Id::unique("dialog");
    let opacity = modal_motion(ctx, id, motion::POP);
    let mut end = None;
    let room = ctx.content_rect();
    // egui's own backdrop would sit in the dialog's layer and scale with it.
    egui::Modal::new(id).backdrop_color(egui::Color32::TRANSPARENT).frame(modal_frame()).show(ctx, |ui| {
        ui.multiply_opacity(opacity);
        ui.set_width((if d.wide { 600.0f32 } else { 440.0 }).min(room.width() - 100.0));
        ui.spacing_mut().item_spacing.y = 6.0;
        ui.label(rt(&d.title, Type::Heading, t.text1));
        if !d.text.is_empty() {
            ui.label(rt(&d.text, Type::Body, t.text2));
        }
        ui.add_space(6.0);
        egui::ScrollArea::vertical().max_height((room.height() - 230.0).max(120.0)).show(ui, |ui| {
            extra(app, ui, &d.extra, &mut end);
            if let Some(End::Every(on)) = end {
                end = None;
                for f in d.fields.iter_mut().filter(|f| matches!(f.what, What::Check)) {
                    f.value = if on { "yes" } else { "" }.into();
                }
            }
            let ready = d.ready();
            for (i, f) in d.fields.iter_mut().enumerate() {
                let salt = egui::Id::unique(("field", &d.title, &f.name));
                let label = (!matches!(f.what, What::Check)).then(|| ui.label(rt(&f.label, Type::Caption, t.text2)).id);
                let r = match &f.what {
                    What::Text | What::Secret => {
                        let secret = matches!(f.what, What::Secret);
                        let edit = egui::TextEdit::singleline(&mut f.value).id(salt).password(secret).desired_width(f32::INFINITY).margin(vec2(10.0, 7.0)).font(regular(13.5));
                        let r = match f.file {
                            Some(_) => ui.allocate_ui_with_layout(vec2(ui.available_width(), 32.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if button(ui, "Choose...", Kind::Secondary, Size::Md).clicked() {
                                    end = Some(End::File(i));
                                }
                                ui.add(edit)
                            }).inner,
                            None => ui.add(edit),
                        };
                        if ready && r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                            end = Some(End::Yes);
                        }
                        Some(r)
                    }
                    What::Long => {
                        let r = ui.add(egui::TextEdit::multiline(&mut f.value).id(salt).desired_width(f32::INFINITY).desired_rows(8).margin(vec2(10.0, 7.0)).font(egui::FontId::monospace(12.5)));
                        if f.file.is_some() && button(ui, "Choose a file...", Kind::Secondary, Size::Sm).clicked() {
                            end = Some(End::File(i));
                        }
                        Some(r)
                    }
                    What::Pick(choices) => {
                        pick(ui, salt, &f.label, choices, &mut f.value);
                        None
                    }
                    What::Check => {
                        let mut on = f.value == "yes";
                        if ui.checkbox(&mut on, rt(&f.label, Type::Body, t.text1)).changed() {
                            f.value = if on { "yes" } else { "" }.into();
                        }
                        None
                    }
                };
                if let (Some(r), Some(label)) = (r, label) {
                    let r = r.labelled_by(label);
                    // Typing can begin at once.
                    if i == 0 && d.fresh && !matches!(d.extra, Extra::Folders { .. }) {
                        r.request_focus();
                    }
                }
                ui.add_space(6.0);
            }
        });
        ui.add_space(8.0);
        ui.allocate_ui_with_layout(vec2(ui.available_width(), 32.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if btn(ui, None, &d.yes, if d.danger { Kind::Danger } else { Kind::Primary }, Size::Md, d.ready(), false).clicked() {
                end = Some(End::Yes);
            }
            if !d.only && ghost(ui, "Cancel").clicked() {
                end = Some(End::No);
            }
        });
    });
    d.fresh = false;
    // Escape closes it. A click beside it doesn't: that would lose what was typed.
    if end.is_none() && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        end = Some(End::No);
    }
    if let Some(End::File(i)) = end {
        return ask_for_file(app, d, i);
    }
    let Some(end) = end else {
        app.dialog = Some(d);
        return;
    };
    if app.at.page == Page::Devices {
        app.load_devices();
    }
    match (end, d.extra) {
        (End::No | End::File(_), _) => {}
        (End::Instead, Extra::Instead(_, act)) => act(app, Answers(HashMap::new())),
        (End::Folder(path), _) => pages::folders(app, path),
        _ => {
            let picked: Vec<String> = d.fields.iter().filter(|f| f.picked.as_ref() == Some(&f.value)).map(|f| format!("{} picked", f.name)).collect();
            (d.act)(app, Answers(d.fields.into_iter().map(|f| (f.name, f.value)).chain(picked.into_iter().map(|p| (p, "yes".into()))).collect()))
        }
    }
}

/// Fills in a field from the system's own file dialog. This one stays open meanwhile.
fn ask_for_file(app: &mut App, d: Dialog, i: usize) {
    let want = match &d.fields[i].file {
        Some(File::Text(folder)) => Want::Open(folder.into()),
        _ => Want::Save(d.fields[i].value.trim().into()),
    };
    let text = matches!(want, Want::Open(_));
    app.dialog = Some(d);
    app.pick_file(want, move |app, path| {
        let found = if text { text_of(&path) } else { Ok(path) };
        let Some(f) = app.dialog.as_mut().and_then(|d| d.fields.get_mut(i)) else { return };
        match found {
            Ok(found) => {
                f.picked = (!text).then(|| found.clone());
                f.value = found;
            }
            Err(e) => app.link.toast(e, false),
        }
    });
}

/// What is in a file that is as small as .env files are.
fn text_of(path: &str) -> Result<String, String> {
    let about = std::fs::metadata(path).map_err(|e| format!("{path}: {e}"))?;
    if !about.is_file() || about.len() > 1_000_000 {
        return Err(format!("{path} is too big for a .env file"));
    }
    std::fs::read_to_string(path).map_err(|e| if e.kind() == std::io::ErrorKind::InvalidData { format!("{path} isn't a text file") } else { format!("{path}: {e}") })
}

fn extra(app: &App, ui: &mut egui::Ui, extra: &Extra, end: &mut Option<End>) {
    let t = tok();
    match extra {
        Extra::None => {}
        Extra::Output(text) => pre(app, ui, text),
        Extra::Links(links) => {
            for (i, (name, link)) in links.iter().enumerate() {
                row(ui, i, None, name, &[], link, |ui| {
                    if button(ui, "Copy", Kind::Secondary, Size::Sm).clicked() {
                        app.copy(link);
                    }
                    if link.starts_with("http") && button(ui, "Open", Kind::Secondary, Size::Sm).clicked() {
                        app.open_page(link);
                    }
                });
            }
        }
        Extra::Code { rows, text } => {
            ui.vertical_centered(|ui| {
                let n = rows.len() + 6;
                let cell = (300.0 / n as f32).floor().max(2.0);
                let (r, resp) = ui.allocate_exact_size(egui::Vec2::splat(cell * n as f32), egui::Sense::hover());
                resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, "Pairing code"));
                ui.painter().rect_filled(r, 8.0, QR_LIGHT);
                for (y, line) in rows.iter().enumerate() {
                    for (x, _) in line.bytes().enumerate().filter(|(_, c)| *c == b'1') {
                        ui.painter().rect_filled(egui::Rect::from_min_size(r.min + vec2((x + 3) as f32, (y + 3) as f32) * cell, egui::Vec2::splat(cell)), 0.0, QR_DARK);
                    }
                }
                ui.add_space(6.0);
                if ghost(ui, "Copy the code for another computer").clicked() {
                    app.copy(text);
                }
            });
        }
        Extra::Folders { parent, folders, top } => {
            let name = |f: &str| f.rsplit(['/', '\\']).find(|p| !p.is_empty()).filter(|_| !top).unwrap_or(f).to_string();
            ui.push_id(folders.first(), |ui| {
                egui::ScrollArea::vertical().max_height(280.0).auto_shrink([false, true]).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    let up = (!top).then(|| ("‹ Up".to_string(), parent.clone().unwrap_or_default()));
                    for (label, path) in up.into_iter().chain(folders.iter().map(|f| (name(f), f.clone()))) {
                        let r = list_row(ui, egui::Id::unique(("folder", &path, &label)), 32.0, false, None);
                        r.resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &label));
                        let c = mix(t.text2, t.text1, r.hover);
                        icon_folder(ui.painter(), egui::Rect::from_center_size(pos2(r.rect.left() + 18.0, r.rect.center().y), vec2(14.0, 14.0)), c);
                        text::put(ui.painter(), pos2(r.rect.left() + 36.0, r.rect.center().y), egui::Align2::LEFT_CENTER, &label, regular(13.5), t.text1, r.rect.width() - 44.0);
                        if r.resp.clicked() {
                            *end = Some(End::Folder(path));
                        }
                    }
                });
            });
            ui.add_space(8.0);
        }
        Extra::Every => {
            ui.horizontal(|ui| {
                if button(ui, "Replace all", Kind::Secondary, Size::Sm).clicked() {
                    *end = Some(End::Every(true));
                }
                if button(ui, "Keep all", Kind::Secondary, Size::Sm).clicked() {
                    *end = Some(End::Every(false));
                }
            });
            ui.add_space(6.0);
        }
        Extra::Instead(label, _) => {
            if button(ui, label, Kind::DangerSoft, Size::Sm).clicked() {
                *end = Some(End::Instead);
            }
            ui.add_space(6.0);
        }
    }
}

// pieces every page uses ----------------------------------------------------------------------------------------------------

/// A drop-down list of (value, words). True when another one was picked.
pub fn pick(ui: &mut egui::Ui, id: egui::Id, label: &str, choices: &[(String, String)], value: &mut String) -> bool {
    let before = value.clone();
    let now = choices.iter().find(|(v, _)| v == value).map_or(value.as_str(), |(_, w)| w).to_string();
    let r = egui::ComboBox::from_id_salt(id).width(200.0f32.min(ui.available_width())).selected_text(now.clone()).show_ui(ui, |ui| {
        for (v, words) in choices {
            ui.selectable_value(value, v.clone(), words);
        }
    });
    r.response.widget_info(|| {
        let mut info = egui::WidgetInfo::labeled(egui::Role::ComboBox, true, label);
        info.current_text_value = Some(now.clone());
        info
    });
    *value != before
}

/// A few choices side by side, or a list when they don't fit.
pub fn choose(ui: &mut egui::Ui, id: &str, label: &str, choices: &[(String, Option<usize>)], now: &mut usize) -> bool {
    let width: f32 = choices.iter().map(|(c, n)| ui.painter().layout_no_wrap(c.clone(), medium(13.0), tok().text1).size().x + if n.is_some() { 48.0 } else { 26.0 }).sum();
    if width < ui.available_width() {
        let items: Vec<(&str, Option<usize>)> = choices.iter().map(|(c, n)| (c.as_str(), *n)).collect();
        return segmented(ui, egui::Id::unique(id), &items, now);
    }
    let list: Vec<(String, String)> = choices.iter().enumerate().map(|(i, (c, _))| (i.to_string(), c.clone())).collect();
    let mut value = now.to_string();
    let changed = pick(ui, egui::Id::unique(id), label, &list, &mut value);
    *now = value.parse().unwrap_or(*now);
    changed
}

/// A line in a card: its state, name, badges and details at the left, what can be done at the right.
pub fn row(ui: &mut egui::Ui, nr: usize, state: Option<&str>, name: &str, badges: &[(&str, Tone)], sub: &str, buttons: impl FnOnce(&mut egui::Ui)) {
    let t = tok();
    let height = if sub.is_empty() { 44.0 } else { 56.0 };
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), height), egui::Sense::hover());
    if nr > 0 {
        ui.painter().rect_filled(egui::Rect::from_min_size(pos2(r.left(), r.top() - ui.spacing().item_spacing.y / 2.0), vec2(r.width(), 1.0)), 0.0, t.hairline);
    }
    let right = pages::at_right(ui, r, ("row", nr, name), |ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        buttons(ui);
    });
    let mut x = r.left();
    if let Some(state) = state {
        status_dot(ui.painter(), pos2(x + 12.0, r.center().y), state, None, ui.input(|i| i.time) as f32);
        x += 30.0;
    }
    let y = if sub.is_empty() { r.center().y } else { r.center().y - 9.0 };
    let said = [name, sub].into_iter().chain(badges.iter().map(|b| b.0)).filter(|s| !s.is_empty()).collect::<Vec<_>>().join(", ");
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &said));
    let end = text::put(ui.painter(), pos2(x, y), egui::Align2::LEFT_CENTER, name, font(Type::Name), t.text1, right - x - 12.0);
    let mut bx = end.right() + 8.0;
    for (words, tone) in badges {
        if right - bx > 40.0 {
            bx = badge_at_max(ui.painter(), pos2(bx, y - 10.0), words, *tone, right - bx - 24.0).right() + 6.0;
        }
    }
    if !sub.is_empty() {
        let g = text::clipped(ui.painter(), sub, regular(12.5), t.text2, right - x - 12.0);
        let cut = g.elided;
        ui.painter().galley(pos2(x, r.center().y + 10.0 - g.size().y / 2.0), g, t.text2);
        if cut {
            resp.on_hover_text(sub);
        }
    }
}

/// Output of a program, with its web addresses as links.
pub fn pre(app: &App, ui: &mut egui::Ui, words: &str) {
    let t = tok();
    egui::Frame::new().fill(t.bg).corner_radius(8.0).inner_margin(egui::Margin::symmetric(12, 10)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        egui::ScrollArea::vertical().id_salt("pre").max_height(260.0).stick_to_bottom(true).auto_shrink([false, true]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            for line in words.lines() {
                linked(app, ui, line, egui::FontId::monospace(12.0), t.text2);
            }
        });
    });
}

fn linked(app: &App, ui: &mut egui::Ui, line: &str, font: egui::FontId, color: egui::Color32) {
    ui.spacing_mut().interact_size.y = 0.0;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        let mut rest = line;
        while !rest.is_empty() {
            let (before, url) = match rest.find("https://").into_iter().chain(rest.find("http://")).min() {
                Some(at) => (&rest[..at], &rest[at..][..rest[at..].find(|c: char| c.is_whitespace() || "\"'<>".contains(c)).unwrap_or(rest.len() - at)]),
                None => (rest, ""),
            };
            if !before.is_empty() {
                ui.label(egui::RichText::new(before).font(font.clone()).color(color));
            }
            if !url.is_empty() && ui.link(egui::RichText::new(url).font(font.clone())).clicked() {
                app.open_page(url);
            }
            rest = &rest[before.len() + url.len()..];
        }
    });
}
