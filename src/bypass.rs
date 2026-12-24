//! Bypass mode: for a while that a person chooses, coding agents may do what otherwise waits for a person to press
//! it. Risky commands, buttons and set-up steps that ask first, presses in environments connected to real services,
//! and commands an agent wrote and asks to run, which then get the environment's variables too. It ends by itself.
//!
//! It never lifts these: protected environments need their name typed by a person, migrations and seeds never run
//! against a remote database, public links stay refused for environments with real data, and agents see variable
//! names, never values. Only a person turns it on: in the window, on a paired device, or with `forge bypass`, which
//! asks them there. Agents may look whether it is on, and end it. Everything it lets through is written to the
//! activity list.

use crate::model::{Activity, Bypass, State, Store};
use anyhow::{Result, bail};
use serde_json::{Value, json};
use std::time::{SystemTime, UNIX_EPOCH};

/// How long it stays on when nobody says.
pub const USUAL_MINUTES: u64 = 60;
pub const LONGEST_MINUTES: u64 = 24 * 60;
/// How much of the activity is kept when it is older than `IN_FULL`, in seconds. What is newer is dropped only when
/// there is more than `MOST` of it.
pub const KEPT: usize = 100;
const IN_FULL: u64 = 48 * 60 * 60;
const MOST: usize = 5000;

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Ends in a colon, so nothing else that Forge seals has this place: a variable's ends in its name.
const PLACE: &str = "bypass until:";

fn text(from: u64, until: u64) -> String {
    format!("{from} {until}")
}

/// Until when it is on, if it is on at `now`. A record that this Forge didn't seal counts as off, and so does one that
/// starts later than `now` or lasts longer than it may: the clock was put back since. A minute of that is normal.
pub fn until(store: &Store, now: u64) -> Option<u64> {
    let record = store.state.bypass.as_ref().filter(|b| b.until > now && b.from <= now + 60 && b.until - now <= LONGEST_MINUTES * 60 + 60)?;
    let sealed = store.vault.unseal(&record.sealed, PLACE).ok()?;
    (sealed == text(record.from, record.until)).then_some(record.until)
}

pub fn is_on(store: &Store) -> bool {
    until(store, now()).is_some()
}

/// `{"on": bool, "until": seconds since 1970 or null}`, for the window's banner and for agents.
pub fn status(store: &Store) -> Value {
    let until = until(store, now());
    json!({"on": until.is_some(), "until": until})
}

/// `2h`, `90m`, `1h30m`, `45` (minutes).
pub fn minutes(text: &str) -> Result<u64> {
    let text = text.trim().to_lowercase();
    let bad = || anyhow::anyhow!("\"{text}\" is no time: write it like 30m, 2h or 1h30m");
    if let Ok(plain) = text.parse::<u64>() {
        return Ok(plain);
    }
    let (mut total, mut digits) = (0u64, String::new());
    for c in text.chars() {
        match c {
            '0'..='9' => digits.push(c),
            'h' | 'm' if !digits.is_empty() => {
                let n: u64 = digits.parse().map_err(|_| bad())?;
                total = total.saturating_add(if c == 'h' { n.saturating_mul(60) } else { n });
                digits.clear();
            }
            _ => return Err(bad()),
        }
    }
    if !digits.is_empty() || text.is_empty() {
        return Err(bad());
    }
    Ok(total)
}

pub fn check(minutes: u64) -> Result<()> {
    if !(1..=LONGEST_MINUTES).contains(&minutes) {
        bail!("bypass mode lasts from 1 minute to 24 hours");
    }
    Ok(())
}

fn push(state: &mut State, project: &str, what: String) {
    state.activity.push(Activity { at: now(), project: project.into(), what });
    let all = state.activity.len();
    let old = state.activity.iter().take(all.saturating_sub(KEPT)).take_while(|a| a.at + IN_FULL < now()).count();
    state.activity.drain(..old.max(all.saturating_sub(MOST)));
}

/// Turns it on for `minutes`, or off with `None`. Only a person turns it on: never do that for an agent. `by`: who,
/// for the activity list.
pub fn set(store: &mut Store, minutes: Option<u64>, by: &str) -> Result<Option<u64>> {
    if let Some(m) = minutes {
        check(m)?;
    }
    let was = until(store, now());
    store.change(|s, vault| {
        let from = now();
        s.bypass = match minutes.map(|m| from + m * 60) {
            Some(until) => Some(Bypass { from, until, sealed: vault.seal(&text(from, until), PLACE)? }),
            None => None,
        };
        match minutes {
            Some(m) => push(s, "", format!("bypass mode on for {}, by {by}", length(m))),
            None if was.is_some() => push(s, "", format!("bypass mode off, by {by}")),
            None => {}
        }
        Ok(s.bypass.as_ref().map(|b| b.until))
    })
}

pub fn length(minutes: u64) -> String {
    match (minutes / 60, minutes % 60) {
        (0, m) => format!("{m} min"),
        (h, 0) => format!("{h} h"),
        (h, m) => format!("{h} h {m} min"),
    }
}

/// Writes down what an agent did that bypass mode let through.
pub fn note(store: &mut Store, project: &str, what: &str) {
    record(store, project, format!("agent, in bypass mode: {what}"));
}

/// Writes something down in the activity list. A failure to write it doesn't stop the work.
pub fn record(store: &mut Store, project: &str, what: String) {
    store.change(|s, _| { push(s, project, what); Ok(()) }).ok();
}

/// The newest first.
pub fn activity(state: &State) -> Value {
    json!(state.activity.iter().rev().map(|a| json!({"at": a.at, "project": a.project, "what": a.what})).collect::<Vec<_>>())
}

// ---- The guards. Each answers whether bypass mode let it through, so the caller writes it down. ----

/// A risky command, button or set-up step: a person says yes every time, and an agent never may, unless bypass mode
/// is on.
pub fn risky(what: &str, risky: bool, by_agent: bool, sure: bool, bypass: bool) -> Result<bool> {
    if !risky {
        return Ok(false);
    }
    if by_agent {
        if bypass {
            return Ok(true);
        }
        bail!("\"{what}\" is risky: it may push, undo, delete or deploy. Only the user can run it, or turn on bypass mode for agents.");
    }
    if !sure {
        bail!("\"{what}\" is risky: it may push, undo, delete or deploy. Say yes to run it.");
    }
    Ok(false)
}

/// A command a person wrote, pressed by an agent in an environment connected to real services.
pub fn real(env: &str, real: &[String], by_agent: bool, foreign: bool, bypass: bool) -> Result<bool> {
    if !by_agent || foreign || real.is_empty() {
        return Ok(false);
    }
    if bypass {
        return Ok(true);
    }
    bail!("{env} is connected to {}, so a person has to press this, or turn on bypass mode for agents", real.join(", "))
}

/// Whether a command an agent or a stranger wrote still runs apart: without the user's secrets and away from anything
/// real. In bypass mode it gets the environment's variables, but only when an agent asks to run it: a person pressing
/// an agent's button keeps the usual rule.
pub fn apart(foreign: bool, by_agent: bool, bypass: bool) -> bool {
    foreign && !(by_agent && bypass)
}

/// A command an agent wrote and runs itself, judged by its words.
pub fn agent_command(command: &str, looks_risky: bool, bypass: bool) -> Result<bool> {
    if !looks_risky {
        return Ok(false);
    }
    if bypass {
        return Ok(true);
    }
    bail!("\"{command}\" may push, undo, delete or deploy, so the user has to run it. Ask them, or make a risky button for it with set_button.")
}

/// A protected environment: the name typed by a person, whatever bypass mode says. There is no bypass here on purpose.
pub fn protected(env: &str, protected: bool, confirmed: bool) -> Result<()> {
    if protected && !confirmed {
        bail!("{env} is protected, so a person has to do this");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_are_read_in_minutes() {
        assert_eq!(minutes("2h").unwrap(), 120);
        assert_eq!(minutes("90m").unwrap(), 90);
        assert_eq!(minutes("1h30m").unwrap(), 90);
        assert_eq!(minutes(" 45 ").unwrap(), 45);
        assert!(minutes("soon").is_err());
        assert!(minutes("2x").is_err());
        assert!(minutes("h").is_err());
        assert!(check(0).is_err());
        assert!(check(24 * 60).is_ok());
        assert!(check(24 * 60 + 1).is_err());
    }

    #[test]
    fn it_ends_by_itself_and_only_forge_turns_it_on() {
        let vault = crate::vault::Vault::with_key(&"07".repeat(32)).unwrap();
        let sealed = |place: &str| vault.seal("400 1000", place).unwrap();
        let on = |until: u64, sealed: String| Some(Bypass { from: 400, until, sealed });
        let mut store = Store { dir: "nowhere".into(), state: State { bypass: on(1000, sealed(PLACE)), ..Default::default() }, vault: crate::vault::Vault::with_key(&"07".repeat(32)).unwrap() };
        assert_eq!(until(&store, 999), Some(1000));
        assert_eq!(until(&store, 1000), None);
        // The clock was put back: a little is normal, more is not.
        assert_eq!((until(&store, 340), until(&store, 339)), (Some(1000), None));
        // Another time beside the seal, no seal, one of another place such as a variable's, one of another key.
        let other = crate::vault::Vault::with_key(&"08".repeat(32)).unwrap().seal("400 1000", PLACE).unwrap();
        // One from before the start was kept.
        let old = Some(Bypass { from: 0, until: 1000, sealed: vault.seal("1000", PLACE).unwrap() });
        let long = Some(Bypass { from: 400, until: 90_000, sealed: vault.seal("400 90000", PLACE).unwrap() });
        for bypass in [old, long, on(2000, sealed(PLACE)), on(1000, String::new()), on(1000, sealed("ab/api/PLACE")), on(1000, other), None] {
            store.state.bypass = bypass;
            assert_eq!(until(&store, 500), None);
        }
        // As a hand would write it into the file.
        store.state = serde_json::from_str(r#"{"bypass":{"until":9999999999}}"#).unwrap();
        assert!(!is_on(&store) && status(&store)["on"] == false);
    }

    #[test]
    fn the_activity_keeps_two_days_and_the_newest_hundred() {
        let line = |at: u64, i: usize| Activity { at, project: "shop".into(), what: format!("{i}") };
        let mut state = State { activity: (0..129).map(|i| line(1000, i)).collect(), ..Default::default() };
        push(&mut state, "shop", "129".into());
        assert_eq!((state.activity.len(), state.activity[0].what.as_str()), (KEPT, "30"));
        assert_eq!(activity(&state)[0]["what"], "129");
        // Many small steps don't push out what was let through today.
        for i in 0..200 {
            push(&mut state, "shop", format!("new {i}"));
        }
        assert_eq!((state.activity.len(), state.activity[0].what.as_str()), (201, "129"));
        state.activity = (0..MOST).map(|i| line(now(), i)).collect();
        push(&mut state, "shop", "last".into());
        assert_eq!((state.activity.len(), state.activity[0].what.as_str()), (MOST, "1"));
    }

    #[test]
    fn risky_work_waits_for_a_person_unless_bypass_is_on() {
        // A person: yes every time, bypass or not.
        assert!(risky("Deploy", true, false, false, true).is_err());
        assert!(!risky("Deploy", true, false, true, false).unwrap());
        // An agent: never, unless bypass mode is on; then it is written down.
        assert!(risky("Deploy", true, true, true, false).is_err());
        assert!(risky("Deploy", true, true, false, true).unwrap());
        assert!(!risky("Build", false, true, false, false).unwrap());
    }

    #[test]
    fn real_services_wait_for_a_person_unless_bypass_is_on() {
        let real = vec!["postgres (remote)".to_string()];
        assert!(real_check(&real, true, false, false).is_err());
        assert!(real_check(&real, true, false, true).unwrap());
        assert!(!real_check(&real, false, false, false).unwrap());
        // An agent's own command runs apart from them instead.
        assert!(!real_check(&real, true, true, false).unwrap());
        assert!(!real_check(&[], true, false, false).unwrap());
    }

    fn real_check(r: &[String], by_agent: bool, foreign: bool, bypass: bool) -> Result<bool> {
        real("staging", r, by_agent, foreign, bypass)
    }

    #[test]
    fn agent_commands_get_the_variables_only_in_bypass_mode() {
        assert!(apart(true, true, false));
        assert!(!apart(true, true, true));
        assert!(!apart(false, false, false));
        // A person pressing an agent's button: no secrets, bypass or not.
        assert!(apart(true, false, true));
        assert!(apart(true, false, false));
        assert!(agent_command("git push", true, false).is_err());
        assert!(agent_command("git push", true, true).unwrap());
        assert!(!agent_command("npm test", false, false).unwrap());
    }

    #[test]
    fn protected_environments_need_the_typed_name_even_in_bypass_mode() {
        // `protected` has no bypass argument at all; this is what every agent path gets.
        assert!(protected("prod", true, false).is_err());
        assert!(protected("prod", true, true).is_ok());
        assert!(protected("local", false, false).is_ok());
    }
}
