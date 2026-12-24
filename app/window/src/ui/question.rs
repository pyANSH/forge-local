//! What a command waits for: a person's yes or no. It comes up over whatever page is open. A dialog that was being filled
//! in waits behind it, and is as it was afterwards.

use super::data::{Approval, ago};
use super::*;

/// Whoever was writing somewhere else when it came up, or pressed twice on the one before, has let go by then.
const PAUSE: Duration = Duration::from_millis(if cfg!(test) { 400 } else { 1000 });

/// The question on screen, and what a person did with it so far.
pub struct Asking {
    id: u64,
    word: String,
    /// Since when it can be read.
    since: Instant,
    /// What had the keyboard before.
    typing: Option<egui::Id>,
}

/// The questions that aren't answered yet, each with the paired computer it is from: those of this computer first.
fn waiting(app: &App) -> Vec<(Option<String>, Approval)> {
    let s = app.link.get();
    let there = s.view.as_ref().and_then(|v| v.computer.clone()).filter(|_| s.trouble.is_none());
    let far = s.overview.iter().filter(|_| there.is_some()).flat_map(|o| &o.approvals);
    let all = s.approvals.iter().flatten().map(|q| (None, q)).chain(far.map(|q| (there.clone(), q)));
    all.filter(|(_, q)| !s.answered.contains(&q.id)).map(|(from, q)| (from, q.clone())).collect()
}

/// Whether one is on screen. No dialog is drawn then.
pub fn show(app: &mut App, ctx: &egui::Context) -> bool {
    let all = waiting(app);
    // The one that is being read stays, whatever else comes.
    let Some((from, q)) = all.iter().find(|(_, q)| app.asking.as_ref().is_some_and(|a| a.id == q.id)).or(all.first()).cloned() else {
        if let Some(gone) = app.asking.take() {
            if !app.link.get().answered.contains(&gone.id) {
                app.link.toast("Nobody waits for that answer any more", true);
            }
            gone.typing.inspect(|id| ctx.memory_mut(|m| m.request_focus(*id)));
        }
        return false;
    };
    let mut asking = match app.asking.take() {
        Some(a) if a.id == q.id => a,
        before => {
            let typing = before.map_or_else(|| ctx.memory(|m| m.focused()), |b| b.typing);
            // From now on no key reaches what is behind it.
            ctx.memory_mut(|m| m.focused().inspect(|id| m.surrender_focus(*id)));
            egui::Popup::close_all(ctx);
            if !ctx.input(|i| i.focused) {
                ctx.send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(egui::UserAttentionType::Informational));
            }
            Asking { id: q.id, word: String::new(), since: Instant::now(), typing }
        }
    };
    // The click that brings the window to the front isn't an answer either.
    if ctx.input(|i| i.events.contains(&egui::Event::WindowFocused(true))) {
        asking.since = Instant::now();
    }
    let early = PAUSE.saturating_sub(asking.since.elapsed());
    ctx.request_repaint_after(if early.is_zero() { Duration::from_secs(20) } else { early });
    let where_ = match &from {
        None => "this computer".to_string(),
        Some(key) => app.link.get().computers.computers.iter().find(|c| c.key == *key).map_or("the paired computer".into(), |c| c.name.clone()),
    };

    let t = tok();
    // The same place as a dialog's, so what is behind them doesn't flash when one follows the other.
    let id = egui::Id::unique("dialog");
    let opacity = modal_motion(ctx, id, motion::POP);
    let room = ctx.content_rect();
    let mut end = None;
    egui::Modal::new(id).backdrop_color(egui::Color32::TRANSPARENT).frame(modal_frame()).show(ctx, |ui| {
        ui.multiply_opacity(opacity);
        ui.set_width(600.0f32.min(room.width() - 100.0));
        ui.spacing_mut().item_spacing.y = 6.0;
        ui.push_id(q.id, |ui| {
            ui.label(rt(&q.title, Type::Heading, t.text1));
            ui.add_space(2.0);
            // A long command has more below, and that has to be seen.
            (ui.spacing_mut().scroll.dormant_handle_opacity, ui.spacing_mut().scroll.floating_allocated_width) = (0.6, 12.0);
            egui::ScrollArea::vertical().max_height((room.height() - if q.typed.is_some() { 280.0 } else { 210.0 }).max(120.0)).auto_shrink([false, true]).show(ui, |ui| {
                said(ui, &q.text);
                ui.add_space(8.0);
                ui.label(rt(format!("Asked {} by a command in a terminal on {where_}. It may be you or a coding agent:", ago(q.asked)), Type::Caption, t.text2));
                code(ui, &q.by);
            });
            ui.add_space(4.0);
            if let Some(word) = &q.typed {
                let label = ui.label(rt(format!("Type {word} to confirm"), Type::Caption, t.text2)).id;
                ui.add(egui::TextEdit::singleline(&mut asking.word).desired_width(f32::INFINITY).margin(vec2(10.0, 7.0)).font(regular(13.5))).labelled_by(label);
                ui.add_space(4.0);
            }
            ui.allocate_ui_with_layout(vec2(ui.available_width(), 32.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let keys = ui.input(|i| i.key_pressed(egui::Key::Enter) || i.key_pressed(egui::Key::Space));
                let fits = q.typed.as_ref().is_none_or(|w| asking.word.trim() == w);
                let allow = btn(ui, None, "Allow", if q.danger { Kind::Danger } else { Kind::Primary }, Size::Md, fits && early.is_zero(), false);
                // It never has the keyboard, so only a click or a screen reader presses it.
                allow.surrender_focus();
                if allow.clicked() && !keys {
                    end = Some(true);
                }
                if button(ui, "Deny", Kind::Secondary, Size::Md).clicked() && (!keys || early.is_zero()) {
                    end = Some(false);
                }
                if all.len() > 1 {
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| ui.label(rt(format!("{} more after this", all.len() - 1), Type::Caption, t.text2)));
                }
            });
        });
    });
    if end.is_none() && early.is_zero() && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        end = Some(false);
    }
    if let Some(yes) = end {
        answer(app, from, q, yes, &asking.word);
    }
    app.asking = Some(asking);
    true
}

fn answer(app: &App, from: Option<String>, q: Approval, yes: bool, word: &str) {
    let args = json!({"id": q.id, "yes": yes, "typed": q.typed.filter(|_| yes).map(|_| word.trim())});
    app.link.get().answered.insert(q.id);
    app.away(move |link, _| {
        let said = (link.ask)(from.as_deref(), "approve", args);
        // Only the engine knows whether it still waits. When it can't say, it is shown again.
        if said.is_err() && !(link.ask)(from.as_deref(), "approvals", json!({})).and_then(read::<Vec<Approval>>).is_ok_and(|all| all.iter().all(|a| a.id != q.id)) {
            link.get().answered.remove(&q.id);
        }
        link.look_again();
        said?;
        link.toast(if yes { "Allowed" } else { "Denied" }, true);
        Ok(())
    });
}

/// Forge's own sentences as they are, and what they quote, which is four spaces in, as code. Nothing in it is a link.
fn said(ui: &mut egui::Ui, text: &str) {
    const QUOTED: &str = "    ";
    for part in text.lines().collect::<Vec<_>>().chunk_by(|a, b| a.starts_with(QUOTED) == b.starts_with(QUOTED)) {
        if part[0].starts_with(QUOTED) {
            code(ui, &part.iter().map(|l| &l[QUOTED.len()..]).collect::<Vec<_>>().join("\n"));
        } else {
            ui.label(rt(part.join("\n"), Type::Body, tok().text2));
        }
    }
}

/// All of it, however long it is.
fn code(ui: &mut egui::Ui, text: &str) {
    let t = tok();
    egui::Frame::new().fill(t.bg).corner_radius(8.0).inner_margin(egui::Margin::symmetric(12, 10)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.add(egui::Label::new(egui::RichText::new(text).font(egui::FontId::monospace(12.0)).color(t.text1)).wrap());
    });
}
