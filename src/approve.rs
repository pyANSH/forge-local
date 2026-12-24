//! Asks a person. A coding agent with a shell can make a terminal and type into it, so a terminal proves nothing. The
//! question goes to the Forge app instead, the process beside the clock, and is answered with a click in the Forge
//! window or on a paired device. The answer comes back sealed with the vault, together with the exact question and a
//! number that is used once, so another program can't say yes in the app's place. Only a server that never had the app
//! asks at the terminal.
//!
//! Paired devices talk to whichever Forge process has the port for them, and that can be `forge serve`. So a question for
//! them waits in there as well, and the first answer counts.
//!
//! Every answer but a yes is a no: a click on no, nobody there for five minutes, an app that doesn't start. None of
//! them falls back to the terminal.
//!
//! This stops an agent that goes through Forge. A program that reads Forge's key, changes Forge's files or presses
//! buttons on the screen is out of its reach.

use crate::bypass::{self, now};
use crate::model::Store;
use crate::vault::{Vault, hex, random};
use crate::link;
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::io::{BufRead, BufReader, ErrorKind, IsTerminal, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, mpsc};
use std::time::{Duration, Instant};

/// How long a question waits for its answer.
const WAIT: Duration = Duration::from_secs(5 * 60);
const MOST_WAITING: usize = 5;
const MOST_CALLERS: usize = 24;
const LONGEST_LINE: u64 = 1024 * 1024;
/// Where the app and `forge serve` write the port that commands knock at.
pub const APP: &str = "app.port";
const SERVE: &str = "serve.port";

/// What a person is asked, in Forge's own words. Names and commands in it can come from an agent or a stranger, so
/// they go through `shown` first.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug, Default)]
#[serde(deny_unknown_fields)]
pub struct Question {
    /// One line that ends in a question mark.
    pub title: String,
    pub text: String,
    /// The word a person has to type, such as the name of a protected environment.
    pub typed: Option<String>,
    pub danger: bool,
    /// It decides who may connect, so it is answered at this computer and never from a device.
    pub here_only: bool,
    /// For the activity list.
    pub project: String,
    /// What was asked for, by whom: the command as it was typed.
    pub by: String,
    /// What else has to be the same after the answer, such as the id of the environment. Not shown.
    pub stamp: String,
    /// On a server without the app: being at a terminal is enough, there is no question.
    #[serde(skip)]
    pub quiet: bool,
    /// It says that something risky runs, so a yes is one to that as well.
    #[serde(skip)]
    pub risky: bool,
}

// ---- the command that asks ----

/// Whether the Forge app asks, and not the terminal: when it ever ran with this data, or is installed beside this program.
pub fn asks_app(store: &Store) -> bool {
    !store.state.settings.app.is_empty() || app_beside().is_some()
}

/// Somebody can be asked at all. A server's program without a terminal has nobody.
pub fn can_ask(store: &Store) -> bool {
    asks_app(store) || std::io::stdin().is_terminal()
}

/// Why the app is asked, for `forge doctor`; `None` on a server, where the terminal is.
pub fn why_app(store: &Store) -> Option<String> {
    let ran = Some(&store.state.settings.app).filter(|a| !a.is_empty()).map(|a| format!("the Forge app has run with this data: {a}"));
    ran.or_else(|| app_beside().map(|a| format!("the Forge app is installed beside this command: {}", a.display())))
}

/// Whether a window opened by this program could be seen. Over SSH, or in a service, it couldn't.
pub fn has_screen() -> bool {
    #[cfg(windows)]
    {
        #[repr(C)]
        struct Flags {
            inherit: i32,
            reserved: i32,
            flags: u32,
        }
        #[link(name = "user32")]
        unsafe extern "system" {
            fn GetProcessWindowStation() -> *mut std::ffi::c_void;
            fn GetUserObjectInformationW(station: *mut std::ffi::c_void, what: i32, into: *mut Flags, length: u32, needed: *mut u32) -> i32;
        }
        const FLAGS: i32 = 1;
        const VISIBLE: u32 = 1;
        let (mut said, mut needed) = (Flags { inherit: 0, reserved: 0, flags: 0 }, 0);
        // SAFETY: the station is this program's own, and `said` is as long as the call is told.
        let known = unsafe { GetUserObjectInformationW(GetProcessWindowStation(), FLAGS, &mut said, size_of::<Flags>() as u32, &mut needed) } != 0;
        !known || said.flags & VISIBLE != 0
    }
    #[cfg(not(windows))]
    {
        !cfg!(target_os = "linux") || ["WAYLAND_DISPLAY", "DISPLAY"].iter().any(|d| std::env::var_os(d).is_some_and(|v| !v.is_empty()))
    }
}

fn app_beside() -> Option<PathBuf> {
    // The command can be a link, such as the one in /usr/local/bin on a Mac.
    let own = std::env::current_exe().ok()?;
    Some(own.canonicalize().unwrap_or(own).with_file_name(format!("forge-app{}", std::env::consts::EXE_SUFFIX))).filter(|p| p.is_file())
}

/// Asks what `question` says a person has to answer now; nothing when that is `None`. Gives the question they said yes
/// to; a no is an error. While it waits nothing is locked and the world goes on, so afterwards it is made again from
/// the newest state and has to be the same.
pub fn person(store: &mut Store, question: impl Fn(&mut Store) -> Result<Option<Question>>) -> Result<Option<Question>> {
    let Some(asked) = question(store)? else { return Ok(None) };
    ask(store, &asked)?;
    *store = Store::open()?;
    if question(store)?.as_ref() != Some(&asked) {
        bail!("something about it changed while the question waited, so nothing was done. Try again");
    }
    Ok(Some(asked))
}

fn ask(store: &Store, question: &Question) -> Result<()> {
    if asks_app(store) { ask_app(store, question, WAIT) } else { ask_here(question) }
}

/// At the terminal, on a server.
fn ask_here(q: &Question) -> Result<()> {
    if !std::io::stdin().is_terminal() {
        bail!("this needs a person to confirm it, and only a person at a terminal can do that here: {}", q.title);
    }
    if q.quiet {
        return Ok(());
    }
    eprintln!("{}\n{}", q.title, q.text);
    match &q.typed {
        Some(word) => eprint!("Type {word} to go on: "),
        None => eprint!("Go on? [y/N] "),
    }
    std::io::stderr().flush()?;
    let mut line = String::new();
    std::io::stdin().read_line(&mut line)?;
    let yes = match &q.typed {
        Some(word) => line.trim() == word,
        None => matches!(line.trim(), "y" | "Y" | "yes"),
    };
    if !yes {
        bail!("nothing was done");
    }
    Ok(())
}

/// One line to the app.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Asked {
    /// Made for this question alone, so an answer counts once.
    nonce: String,
    /// The question as text, so both sides seal the very same.
    question: String,
    /// Proves that Forge itself asks: another program can't put words into the window.
    seal: String,
}

/// Neither is a place where Forge seals what somebody gives it: those of variables end in a name, this one in a brace.
fn place(what: &str, nonce: &str, question: &str) -> String {
    format!("approval {what} {nonce} {question}")
}
const ASKED: &str = "asked";
const YES: &str = "yes";
const NO: &str = "no";

fn ask_app(store: &Store, q: &Question, wait: Duration) -> Result<()> {
    let question = serde_json::to_string(&Question { by: asker(), ..q.clone() })?;
    let nonce = hex(&random::<16>()?);
    let seal = store.vault.seal(ASKED, &place("question", &nonce, &question))?;
    let line = serde_json::to_string(&Asked { nonce: nonce.clone(), question: question.clone(), seal })?;
    let doors = reach(store, &line, q.here_only)?;
    let (window, device) = (doors.iter().any(|d| d.window), doors.iter().any(|d| d.device));
    // Never on standard output: that belongs to what the command answers.
    eprintln!("{}: {}", if !device { "Answer in the Forge window of this computer" } else if window { "Answer in the Forge window, or on a paired device" } else { "Answer on a paired device" }, q.title);
    let mut hang_up = Vec::new();
    let (tell, said) = mpsc::channel();
    for mut door in doors {
        door.from.get_ref().set_read_timeout(Some(wait + Duration::from_secs(10)))?;
        hang_up.push(door.from.get_ref().try_clone()?);
        let tell = tell.clone();
        std::thread::spawn(move || tell.send(hear_line(&mut door.from)));
    }
    drop(tell);
    // One that can't answer leaves it to the other.
    let mut end = Err(anyhow::anyhow!("nobody was asked"));
    for said in said {
        end = said.context("Forge was closed before anybody answered, so nothing was done").and_then(|said| check(&store.vault, &nonce, &question, &said));
        if end.is_ok() {
            break;
        }
    }
    // So the question goes away where it still waits, however long this command goes on.
    hang_up.iter().for_each(|d| drop(d.shutdown(Shutdown::Both)));
    if !end? {
        bail!("the answer was no, so nothing was done");
    }
    Ok(())
}

/// The answer to exactly this question. Only a sealed one is any.
fn check(vault: &Vault, nonce: &str, question: &str, said: &Value) -> Result<bool> {
    if let Some(why) = said["error"].as_str() {
        bail!("{}. Nothing was done", shown(why));
    }
    match vault.unseal(said["answer"].as_str().unwrap_or_default(), &place("answer", nonce, question)).as_deref() {
        Ok(YES) => Ok(true),
        Ok(NO) => Ok(false),
        _ => bail!("what answered isn't the Forge app with this data, so that counts as a no. Nothing was done"),
    }
}

/// The command as it was typed, for the person who is asked.
fn asker() -> String {
    let mut words: Vec<String> = std::env::args().skip(1).collect();
    // What follows can be long, and the question says it already.
    if words.first().is_some_and(|w| w == "ask") {
        words.truncate(2);
    }
    let folder = std::env::current_dir().map_or(String::new(), |d| format!(", in {}", d.display()));
    shown(&format!("forge {}{folder}", words.join(" ")))
}

/// A Forge process where the question waits, and who sees it there.
struct Door {
    from: BufReader<TcpStream>,
    window: bool,
    device: bool,
}

enum Knock {
    /// The question waits.
    Waits(Door),
    Refused(String),
    /// Something is there that doesn't know the word: an older app, or another program that got the port since.
    Silent,
    Nobody,
}

/// Brings the question to everyone who can answer it.
fn reach(store: &Store, line: &str, here_only: bool) -> Result<Vec<Door>> {
    // Where `forge serve` has the devices, the app has none.
    let served = if here_only { Knock::Nobody } else { knock(&store.dir, SERVE, line) };
    match (reach_app(store, line), served) {
        (Ok(app), Knock::Waits(serve)) => Ok(vec![serve, app]),
        (Err(_), Knock::Waits(serve)) => Ok(vec![serve]),
        (app, _) => Ok(vec![app?]),
    }
}

/// The app is started when it doesn't run.
fn reach_app(store: &Store, line: &str) -> Result<Door> {
    allow_front();
    let begun = Instant::now();
    let mut started = false;
    loop {
        let silent = match knock(&store.dir, APP, line) {
            Knock::Waits(app) => return Ok(app),
            Knock::Refused(why) => bail!("{}. Nothing was done", shown(&why)),
            Knock::Silent => true,
            Knock::Nobody => false,
        };
        if !started {
            start_app(store)?;
            started = true;
        }
        if begun.elapsed() > Duration::from_secs(if silent { 10 } else { 30 }) {
            bail!("{}. Nothing was done", if silent { "the Forge app that runs now is older than this command. Quit Forge beside the clock and open it again" } else { "the Forge app didn't start, and only there a person can say yes to this. Open Forge and try again" });
        }
        std::thread::sleep(Duration::from_millis(400));
    }
}

fn knock(dir: &Path, at: &str, line: &str) -> Knock {
    let Some(port) = std::fs::read_to_string(dir.join(at)).ok().and_then(|p| p.trim().parse::<u16>().ok()) else { return Knock::Nobody };
    let Ok(mut app) = TcpStream::connect_timeout(&SocketAddr::from(([127, 0, 0, 1], port)), Duration::from_secs(2)) else { return Knock::Nobody };
    let few = Some(Duration::from_secs(5));
    if app.set_read_timeout(few).and_then(|_| app.set_write_timeout(few)).and_then(|_| app.write_all(format!("ask {line}\n").as_bytes())).is_err() {
        return Knock::Silent;
    }
    let mut from = BufReader::new(app);
    match hear_line(&mut from) {
        Some(said) if said["waiting"] == true => Knock::Waits(Door { from, window: said["window"] == true, device: said["device"] == true }),
        Some(said) if said["error"].is_string() => Knock::Refused(said["error"].as_str().unwrap_or_default().into()),
        _ => Knock::Silent,
    }
}

fn hear_line(from: &mut BufReader<TcpStream>) -> Option<Value> {
    let mut line = Vec::new();
    from.take(64 * 1024).read_until(b'\n', &mut line).ok()?;
    serde_json::from_slice(&line).ok()
}

/// Hidden, and apart from this command, so it outlives it and nobody who reads this command's output waits for it.
fn start_app(store: &Store) -> Result<()> {
    let known = Some(PathBuf::from(&store.state.settings.app)).filter(|p| p.is_file());
    // Without a screen it would run unseen, and keep the one that a person opens from starting.
    if !has_screen() {
        bail!("only a person can say yes to this, in the Forge window. Forge isn't open, and there is no screen here to open it on. Open it on this computer's own screen and try again. On a server, `forge doctor` says who can answer. Nothing was done");
    }
    let program = app_beside().or(known).context("only a person can say yes to this, in the Forge window, and the Forge app isn't installed here any more. Install it again, or see `forge doctor`. Nothing was done")?;
    #[cfg(windows)]
    crate::keep::keep_output_to_ourselves();
    let mut command = crate::docker::command(&program.to_string_lossy());
    command.arg("--hidden").current_dir(&store.dir).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    // Whoever asks chose these, and they would put code of theirs into the window.
    for name in ["LD_PRELOAD", "LD_AUDIT", "LD_LIBRARY_PATH", "DYLD_INSERT_LIBRARIES", "DYLD_LIBRARY_PATH"] {
        command.env_remove(name);
    }
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    let mut child = command.spawn().with_context(|| program.display().to_string())?;
    std::thread::spawn(move || child.wait());
    Ok(())
}

/// Lets the window come to the front, which Windows allows only with the word of the program a person just used.
pub fn allow_front() {
    #[cfg(windows)]
    {
        #[link(name = "user32")]
        unsafe extern "system" {
            fn AllowSetForegroundWindow(process: u32) -> i32;
        }
        const ANY: u32 = u32::MAX;
        // SAFETY: takes a number and touches no memory.
        unsafe { AllowSetForegroundWindow(ANY) };
    }
}

// ---- the app and `forge serve`, where the questions wait ----

struct Waiting {
    id: u64,
    nonce: String,
    /// As the command sealed it.
    text: String,
    question: Question,
    asked: u64,
    /// The command that asks. It hangs up when it ends, for example with Ctrl+C.
    caller: TcpStream,
}

#[derive(Default)]
struct Queue {
    waiting: Vec<Waiting>,
    /// What became of the last ones, for a person who answers too late.
    ended: VecDeque<(u64, &'static str)>,
}

impl Queue {
    fn end(&mut self, at: usize, how: &'static str) -> Waiting {
        let gone = self.waiting.remove(at);
        self.ended.push_back((gone.id, how));
        if self.ended.len() > 50 {
            self.ended.pop_front();
        }
        gone
    }
}

static QUEUE: Mutex<Queue> = Mutex::new(Queue { waiting: Vec::new(), ended: VecDeque::new() });
static CHANGED: Condvar = Condvar::new();
type Tell = Arc<dyn Fn(bool) + Send + Sync>;
static TELL: Mutex<Option<Tell>> = Mutex::new(None);

fn queue() -> MutexGuard<'static, Queue> {
    QUEUE.lock().unwrap_or_else(|e| e.into_inner())
}

/// Calls `tell` whenever a question comes (`true`) or goes (`false`). Whoever is told has the window for it.
pub fn on_change(tell: impl Fn(bool) + Send + Sync + 'static) {
    *TELL.lock().unwrap_or_else(|e| e.into_inner()) = Some(Arc::new(tell));
}

/// Never while the queue is held: whoever is told looks into it.
fn changed(new: bool) {
    CHANGED.notify_all();
    let tell = TELL.lock().unwrap_or_else(|e| e.into_inner()).clone();
    if let Some(tell) = tell {
        tell(new);
    }
}

/// The window couldn't open. A question that no paired device can answer either doesn't wait for nobody.
pub fn no_window() {
    let device = Store::open().is_ok_and(|s| link::has_devices(&s));
    let gone: Vec<Waiting> = {
        let mut q = queue();
        let gone: Vec<usize> = (0..q.waiting.len()).rev().filter(|at| !device || q.waiting[*at].question.here_only).collect();
        gone.into_iter().map(|at| q.end(at, GONE)).collect()
    };
    for w in &gone {
        say(&w.caller, &json!({"error": "the Forge app that runs now can't open its window: the screen it was started on is gone. Open Forge again on your screen, then try once more"}));
    }
    if !gone.is_empty() {
        changed(false);
    }
}

/// The app runs with this data, and has a screen. From now on questions come to it and never to a terminal, also after
/// it ended.
pub fn app_runs(store: &mut Store) -> Result<()> {
    // What is in an AppImage is gone when it ends.
    let program = std::env::var_os("APPIMAGE").filter(|i| !i.is_empty()).map(PathBuf::from).map_or_else(std::env::current_exe, Ok)?;
    store.change(|s, vault| {
        link::seal_devices(s, vault)?;
        s.settings.app = program.display().to_string();
        Ok(())
    })
}

/// `forge serve` has the paired devices, so questions they may answer wait in here too.
pub fn serve(store: &Store) -> Result<()> {
    wait_at(open_door(&store.dir, SERVE)?, || {});
    Ok(())
}

/// Any program of this computer can knock here. All it gets is Forge's window in front, or, when it is Forge's own
/// command, a question in there. The answer never comes in through this door.
pub fn open_door(dir: &Path, name: &str) -> Result<TcpListener> {
    let door = TcpListener::bind(("127.0.0.1", 0))?;
    std::fs::write(dir.join(name), door.local_addr()?.port().to_string())?;
    Ok(door)
}

/// Hears whoever knocks. `show` opens the window.
pub fn wait_at(door: TcpListener, show: impl Fn() + Clone + Send + 'static) {
    std::thread::spawn(move || {
        for caller in door.incoming().flatten() {
            let show = show.clone();
            // A question waits for minutes, and nobody else waits for that.
            std::thread::spawn(move || hear_for(caller, show, WAIT));
        }
    });
}

/// `show` opens the window. `ask` brings a question; it never brings an answer.
fn hear_for(mut caller: TcpStream, show: impl Fn(), wait: Duration) {
    static CALLERS: AtomicUsize = AtomicUsize::new(0);
    struct Counted;
    impl Drop for Counted {
        fn drop(&mut self) {
            CALLERS.fetch_sub(1, Ordering::SeqCst);
        }
    }
    let before = CALLERS.fetch_add(1, Ordering::SeqCst);
    let _counted = Counted;
    let Some(line) = (before < MOST_CALLERS).then(|| first_line(&mut caller)).flatten() else { return };
    if line == b"show" {
        show();
    } else if let Some(asked) = line.strip_prefix(b"ask ")
        && let Err(why) = wait_for(&caller, asked, wait)
    {
        say(&caller, &json!({"error": format!("{why:#}")}));
    }
}

/// Whoever knocks says at once what they want, or has to go.
fn first_line(caller: &mut TcpStream) -> Option<Vec<u8>> {
    let end = Instant::now() + Duration::from_secs(3);
    caller.set_write_timeout(Some(Duration::from_secs(3))).ok()?;
    let mut line = Vec::new();
    let mut piece = [0; 16 * 1024];
    loop {
        caller.set_read_timeout(Some(end.checked_duration_since(Instant::now()).filter(|d| !d.is_zero())?)).ok()?;
        let n = caller.read(&mut piece).ok().filter(|n| *n > 0)?;
        line.extend_from_slice(&piece[..n]);
        if let Some(end) = line.iter().position(|b| *b == b'\n') {
            line.truncate(end);
            return Some(line);
        }
        if line.len() as u64 > LONGEST_LINE {
            return None;
        }
    }
}

fn say(mut caller: &TcpStream, what: &Value) -> bool {
    caller.write_all(format!("{what}\n").as_bytes()).is_ok()
}

/// The command says nothing more, so this only finds out whether it is still there.
fn is_there(caller: &TcpStream) -> bool {
    matches!(caller.peek(&mut [0]), Err(e) if e.kind() == ErrorKind::WouldBlock)
}

/// Lets a question wait for its answer, for as long as somebody waits for that. An error goes back to the command.
fn wait_for(caller: &TcpStream, asked: &[u8], wait: Duration) -> Result<()> {
    let another = "the Forge app that runs now is another version than this command. Quit Forge beside the clock and open it again";
    let asked: Asked = serde_json::from_slice(asked).context(another)?;
    if asked.nonce.len() != 32 || !asked.nonce.bytes().all(|b| b.is_ascii_hexdigit()) {
        bail!("{another}");
    }
    let store = Store::open()?;
    let sealed = store.vault.unseal(&asked.seal, &place("question", &asked.nonce, &asked.question));
    if !sealed.is_ok_and(|s| s == ASKED) {
        bail!("the Forge app has another vault key than this command. A keychain that is locked, over SSH for example, does that");
    }
    let question: Question = serde_json::from_str(&asked.question).context(another)?;
    let window = TELL.lock().unwrap_or_else(|e| e.into_inner()).is_some();
    let device = !question.here_only && link::has_devices(&store);
    if !window && !device {
        bail!("no paired device can answer this");
    }
    if !say(caller, &json!({"waiting": true, "window": window, "device": device})) {
        return Ok(());
    }
    caller.set_nonblocking(true)?;
    let id = u64::from_le_bytes(random::<8>()?) >> 11; // A page in JavaScript has to be able to say it.
    let older = {
        let mut q = queue();
        let same = q.waiting.iter().position(|w| Question { by: question.by.clone(), ..w.question.clone() } == question);
        if same.is_none() && q.waiting.len() >= MOST_WAITING {
            bail!("{MOST_WAITING} other questions wait for an answer already");
        }
        // Shown once, and a yes counts once: for the command that asked last.
        let older = same.map(|at| q.end(at, "it was asked again since. Answer the newer one"));
        q.waiting.push(Waiting { id, nonce: asked.nonce, text: asked.question, question, asked: now(), caller: caller.try_clone()? });
        older
    };
    if let Some(older) = older {
        say(&older.caller, &json!({"error": "the same was asked again, so this question was taken back"}));
    }
    changed(true);
    let end = Instant::now() + wait;
    loop {
        let (there, late) = (is_there(caller), Instant::now() > end);
        {
            let mut q = queue();
            let Some(at) = q.waiting.iter().position(|w| w.id == id) else { return Ok(()) };
            if there && !late {
                drop(CHANGED.wait_timeout(q, Duration::from_millis(400)));
                continue;
            }
            q.end(at, if there { "nobody answered in time, so the command gave up" } else { GONE });
        }
        changed(false);
        if there {
            bail!("nobody answered in time");
        }
        return Ok(());
    }
}

const GONE: &str = "nobody waits for this answer any more: the command has ended";

/// The questions that wait, the oldest first. A paired device gets only those it may answer.
pub fn waiting(here: bool) -> Value {
    queue()
        .waiting
        .iter()
        .filter(|w| here || !w.question.here_only)
        .map(|w| json!({"id": w.id, "title": w.question.title, "text": w.question.text, "typed": w.question.typed, "danger": w.question.danger, "asked": w.asked, "by": w.question.by}))
        .collect()
}

/// A person's answer: `{id, yes, typed?}`. `by`: who, for the activity list. `here`: at this computer's own window.
/// A wrong word is an error, and the question stays.
pub fn decide(by: &str, here: bool, a: &Value) -> Result<Value> {
    let (id, yes) = (a["id"].as_u64().context("id")?, a["yes"].as_bool().context("yes: true or false")?);
    let mut store = Store::open()?;
    let w = {
        let mut q = queue();
        let Some(at) = q.waiting.iter().position(|w| w.id == id) else {
            bail!("{}", q.ended.iter().find(|(e, _)| *e == id).map_or("nobody waits for this answer", |(_, how)| how));
        };
        let question = &q.waiting[at].question;
        if question.here_only && !here {
            bail!("this decides who may connect to the computer, so it is answered in the Forge window of the computer itself");
        }
        if let Some(word) = question.typed.as_ref().filter(|w| yes && a["typed"].as_str().map(str::trim) != Some(w)) {
            bail!("type {word} to confirm");
        }
        let there = is_there(&q.waiting[at].caller);
        q.end(at, if there { "it was answered already" } else { GONE })
    };
    changed(false);
    let sealed = store.vault.seal(if yes { YES } else { NO }, &place("answer", &w.nonce, &w.text))?;
    if !is_there(&w.caller) || !say(&w.caller, &json!({"answer": sealed})) {
        bail!("{GONE}");
    }
    bypass::record(&mut store, &w.question.project, format!("{} to \"{}\", by {by}", if yes { "yes" } else { "no" }, w.question.title));
    Ok(json!(true))
}

// ---- words from elsewhere ----

/// Words that came from an agent, a stranger's file or a command, as a question shows them: on one line, with everything
/// visible that would be invisible, move the rest out of sight or turn it around, and with the middle left out when they
/// are very long.
pub fn shown(text: &str) -> String {
    const MOST: usize = 1600;
    const END: usize = 400;
    let mut out = String::new();
    let mut spaces = 0;
    for c in text.chars().map(Some).chain([None]) {
        if c == Some(' ') {
            spaces += 1;
            continue;
        }
        match std::mem::take(&mut spaces) {
            n if n > 4 => out += &format!(" [{n} spaces] "),
            n => out.extend(std::iter::repeat_n(' ', n)),
        }
        let Some(c) = c else { break };
        match c {
            '\n' => out += "\\n",
            '\r' => out += "\\r",
            '\t' => out += "\\t",
            c if c.is_control() || c.is_whitespace() || unseen(c) => out += &format!("\\u{{{:x}}}", c as u32),
            c => out.push(c),
        }
    }
    let count = out.chars().count();
    if count <= MOST + END {
        return out;
    }
    let at = |n: usize| out.char_indices().nth(n).map_or(out.len(), |(i, _)| i);
    format!("{} [{} characters are left out here] {}", &out[..at(MOST)], count - MOST - END, &out[at(count - END)..])
}

/// Takes no room, or changes the direction of what follows.
fn unseen(c: char) -> bool {
    matches!(c, '\u{ad}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}' | '\u{180b}'..='\u{180f}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}'
        | '\u{2060}'..='\u{206f}' | '\u{2800}' | '\u{3164}' | '\u{feff}' | '\u{ffa0}' | '\u{fff0}'..='\u{fffb}' | '\u{e0000}'..='\u{e0fff}')
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::tests::{finished, fresh};
    use crate::api::{from_paired, from_window};
    use crate::model::Env;
    use std::thread::JoinHandle;

    #[test]
    fn words_from_elsewhere_are_shown_as_they_are() {
        assert_eq!(shown("npm run  build"), "npm run  build");
        assert_eq!(shown("echo ok\nrm -rf /\r\t\u{0}"), "echo ok\\nrm -rf /\\r\\t\\u{0}");
        // Turns the rest around, takes no room, or looks like a space.
        assert_eq!(shown("a\u{202e}b\u{200b}c\u{2028}d\u{a0}e\u{3164}"), "a\\u{202e}b\\u{200b}c\\u{2028}d\\u{a0}e\\u{3164}");
        assert_eq!(shown(&format!("npm test{}; git push", " ".repeat(300))), "npm test [300 spaces] ; git push");
        let long = shown(&format!("begin {} end", "x".repeat(9000)));
        assert!(long.chars().count() < 2100 && long.starts_with("begin") && long.ends_with(" end") && long.contains("7010 characters are left out"), "{long}");
    }

    fn vault(key: &str) -> Vault {
        Vault::with_key(&key.repeat(32)).unwrap()
    }

    #[test]
    fn only_a_sealed_yes_to_this_question_is_one() {
        let (v, nonce, question) = (vault("07"), "a".repeat(32), r#"{"title":"Press?"}"#);
        let said = |by: &Vault, what: &str, place: String| check(&v, &nonce, question, &json!({"answer": by.seal(what, &place).unwrap()}));
        assert!(said(&v, YES, place("answer", &nonce, question)).unwrap());
        assert!(!said(&v, NO, place("answer", &nonce, question)).unwrap());
        for (by, what, place) in [
            // Another number, as when an old answer is said again; another question; another key.
            (&v, YES, place("answer", &"b".repeat(32), question)),
            (&v, YES, place("answer", &nonce, r#"{"title":"Look?"}"#)),
            (&vault("08"), YES, place("answer", &nonce, question)),
            // The seal the command itself sent, and other words.
            (&v, ASKED, place("question", &nonce, question)),
            (&v, YES, place("question", &nonce, question)),
            (&v, "maybe", place("answer", &nonce, question)),
        ] {
            assert!(said(by, what, place).unwrap_err().to_string().contains("counts as a no"));
        }
        for plain in [json!({"answer": "yes"}), json!({"answer": true}), json!({}), json!({"waiting": true}), json!("yes")] {
            assert!(check(&v, &nonce, question, &plain).is_err());
        }
        // Forge seals any text as a variable, and the id of an environment is in a file. The place still can't be this one.
        let wanted = place("answer", &nonce, question);
        let (id, rest) = wanted.split_at(10);
        assert!(Env { id: id.into(), ..Default::default() }.set(&v, "*", rest, YES).is_err());
    }

    /// The app's door, as background.rs has it.
    fn door(store: &Store, wait: Duration) {
        let door = open_door(&store.dir, APP).unwrap();
        std::thread::spawn(move || {
            for caller in door.incoming().flatten() {
                std::thread::spawn(move || hear_for(caller, || {}, wait));
            }
        });
    }
    /// A listener that isn't Forge's.
    fn made_up(store: &Store, at: &str, answer: impl Fn(Value) -> Vec<Value> + Send + 'static) {
        let door = open_door(&store.dir, at).unwrap();
        std::thread::spawn(move || {
            for mut caller in door.incoming().flatten() {
                let line = first_line(&mut caller).unwrap();
                for said in answer(serde_json::from_slice(&line[4..]).unwrap()) {
                    say(&caller, &said);
                }
            }
        });
    }
    fn ask_away(q: &Question) -> JoinHandle<Result<()>> {
        let q = q.clone();
        std::thread::spawn(move || ask_app(&Store::open().unwrap(), &q, WAIT))
    }
    /// The questions once there are so many.
    fn wait_until(count: usize) -> Vec<Value> {
        for _ in 0..200 {
            let all = from_window(None, "approvals", &json!({})).unwrap();
            if all.as_array().unwrap().len() == count {
                return all.as_array().unwrap().clone();
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        panic!("there never were {count} questions");
    }
    fn why<T>(r: Result<T>) -> String {
        format!("{:#}", r.err().expect("an error"))
    }

    #[test]
    fn a_question_waits_in_the_app_until_a_person_answers() {
        fresh();
        let mut store = Store::open().unwrap();
        // One that an older Forge paired. It is sealed as soon as this one waits for devices, whatever is installed beside it.
        store.change(|s, _| { s.settings.devices = true; s.devices.insert("aa".into(), serde_json::from_value(json!({"name": "phone", "added": 1})).unwrap()); Ok(()) }).unwrap();
        assert!(!link::has_devices(&store));
        link::listen().unwrap();
        store = Store::open().unwrap();
        assert!(link::has_devices(&store));
        let phone = |op: &str, a: Value| from_paired("the paired device phone", op, &a);
        let here = |op: &str, a: Value| from_window(None, op, &a);
        let q = Question { title: "Turn it on?".into(), text: "All of it.".into(), typed: Some("bypass".into()), danger: true, ..Default::default() };

        // It ran once, so the terminal is out. Nothing listens and nothing can be started: a no.
        store.change(|s, _| { s.settings.app = "/nowhere/forge-app".into(); Ok(()) }).unwrap();
        assert!(asks_app(&store) && can_ask(&store));
        let nobody = if has_screen() { "isn't installed here any more" } else { "no screen here" };
        assert!(why(person(&mut store, |_| Ok(Some(q.clone())))).contains(nobody));
        assert!(person(&mut store, |_| Ok(None)).unwrap().is_none());

        // `forge serve` has the devices, so they answer without the app. What is only for the window here has nobody.
        let pairing = Question { title: "Let a new device in?".into(), here_only: true, ..Default::default() };
        serve(&store).unwrap();
        let asked = ask_away(&Question { title: "Answer there?".into(), ..q.clone() });
        phone("approve", json!({"id": wait_until(1)[0]["id"], "yes": true, "typed": "bypass"})).unwrap();
        asked.join().unwrap().unwrap();
        assert!(why(ask_app(&store, &pairing, WAIT)).contains(nobody));
        // Nor has anything when no device is let in.
        store.change(|s, _| { s.settings.devices = false; Ok(()) }).unwrap();
        assert!(why(ask_app(&store, &q, WAIT)).contains(nobody));
        store.change(|s, _| { s.settings.devices = true; Ok(()) }).unwrap();
        std::fs::remove_file(store.dir.join(SERVE)).unwrap();

        let seen = Arc::new(AtomicUsize::new(0));
        let new = seen.clone();
        on_change(move |is_new| { new.fetch_add(is_new.into(), Ordering::SeqCst); });
        door(&store, WAIT);
        // The word has to be right, and a yes counts once.
        let asked = ask_away(&q);
        let one = wait_until(1).remove(0);
        assert_eq!((&one["title"], &one["text"], &one["typed"], &one["danger"]), (&json!("Turn it on?"), &json!("All of it."), &json!("bypass"), &json!(true)));
        assert!(one["asked"].as_u64().unwrap() > now() - 60 && one["by"].as_str().unwrap().starts_with("forge "));
        assert_eq!(phone("approvals", json!({})).unwrap(), json!([one]));
        assert_eq!(phone("overview", json!({})).unwrap()["approvals"][0]["id"], one["id"]);
        assert!(why(here("approve", json!({"id": one["id"], "yes": true}))).contains("type bypass"));
        assert!(why(here("approve", json!({"id": one["id"], "yes": true, "typed": "bypas"}))).contains("type bypass"));
        assert!(here("approve", json!({"id": one["id"], "yes": "true", "typed": "bypass"})).is_err());
        assert_eq!(wait_until(1)[0], one);
        phone("approve", json!({"id": one["id"], "yes": true, "typed": " bypass "})).unwrap();
        asked.join().unwrap().unwrap();
        assert!(why(here("approve", json!({"id": one["id"], "yes": false}))).contains("answered already"));
        assert!(why(here("approve", json!({"id": 7, "yes": true}))).contains("nobody waits"));
        assert_eq!(seen.load(Ordering::SeqCst), 1);
        assert_eq!(here("activity", json!({})).unwrap().as_array().unwrap().iter().filter(|a| a["what"] == "yes to \"Turn it on?\", by the paired device phone").count(), 1);

        // A no needs no word.
        let asked = ask_away(&q);
        here("approve", json!({"id": wait_until(1)[0]["id"], "yes": false})).unwrap();
        assert!(why(asked.join().unwrap()).contains("the answer was no"));

        // Asked twice, shown once; the yes is for the one that asked last.
        let first = ask_away(&q);
        let old = wait_until(1).remove(0);
        let second = ask_away(&q);
        assert!(why(first.join().unwrap()).contains("asked again"));
        let new = wait_until(1).remove(0);
        assert!(why(here("approve", json!({"id": old["id"], "yes": true, "typed": "bypass"}))).contains("newer one"));
        here("approve", json!({"id": new["id"], "yes": true, "typed": "bypass"})).unwrap();
        second.join().unwrap().unwrap();

        // Letting a device in is nothing for a device.
        let asked = ask_away(&pairing);
        let id = wait_until(1)[0]["id"].clone();
        assert_eq!(phone("approvals", json!({})).unwrap(), json!([]));
        assert!(why(phone("approve", json!({"id": id, "yes": true}))).contains("decides who may connect to the computer, so it is answered in the Forge window of the computer itself"));
        here("approve", json!({"id": id, "yes": true})).unwrap();
        asked.join().unwrap().unwrap();

        // The window doesn't open: only what a device can answer goes on waiting.
        let (one, other) = (ask_away(&pairing), ask_away(&q));
        wait_until(2);
        no_window();
        assert!(why(one.join().unwrap()).contains("can't open its window"));
        here("approve", json!({"id": wait_until(1)[0]["id"], "yes": true, "typed": "bypass"})).unwrap();
        other.join().unwrap().unwrap();

        // At two doors the first answer counts, and one that has none leaves it to the other.
        for said in [json!({"answer": "yes"}), json!({"error": "nobody answered in time"})] {
            made_up(&store, SERVE, move |_| vec![json!({"waiting": true, "device": true}), said.clone()]);
            let asked = ask_away(&q);
            here("approve", json!({"id": wait_until(1)[0]["id"], "yes": true, "typed": "bypass"})).unwrap();
            asked.join().unwrap().unwrap();
        }
        // The other one hears that it is over.
        let (left, gone) = mpsc::channel();
        let elsewhere = open_door(&store.dir, SERVE).unwrap();
        std::thread::spawn(move || {
            let mut caller = elsewhere.accept().unwrap().0;
            first_line(&mut caller);
            say(&caller, &json!({"waiting": true, "device": true}));
            caller.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
            left.send(caller.read(&mut [0]).is_ok_and(|n| n == 0))
        });
        let asked = ask_away(&q);
        here("approve", json!({"id": wait_until(1)[0]["id"], "yes": false})).unwrap();
        assert!(why(asked.join().unwrap()).contains("the answer was no"));
        assert!(gone.recv().unwrap());
        std::fs::remove_file(store.dir.join(SERVE)).unwrap();

        // What changed while it waited is another question.
        let state = Arc::new(Mutex::new("one"));
        let (now_it_is, mut own) = (state.clone(), Store::open().unwrap());
        let asked = std::thread::spawn(move || person(&mut own, |_| Ok(Some(Question { title: "Press?".into(), stamp: now_it_is.lock().unwrap().to_string(), ..Default::default() }))));
        let id = wait_until(1)[0]["id"].clone();
        *state.lock().unwrap() = "two";
        here("approve", json!({"id": id, "yes": true})).unwrap();
        assert!(why(asked.join().unwrap()).contains("changed while the question waited"));

        // Five wait, the sixth is refused. All of them hang up, and nothing is left.
        let line = |n: usize, seal: &str| {
            let (nonce, question) = (hex(&random::<16>().unwrap()), serde_json::to_string(&Question { title: format!("{n}?"), ..Default::default() }).unwrap());
            let seal = store.vault.seal(seal, &place("question", &nonce, &question)).unwrap();
            serde_json::to_string(&Asked { nonce, question, seal }).unwrap()
        };
        let mut callers: Vec<_> = (0..MOST_WAITING).map(|n| match knock(&store.dir, APP, &line(n, ASKED)) { Knock::Waits(app) => app.from, _ => panic!("{n} doesn't wait") }).collect();
        let last = wait_until(MOST_WAITING).pop().unwrap();
        let Knock::Waits(mut sixth) = knock(&store.dir, APP, &line(9, ASKED)) else { panic!("the sixth") };
        assert!(hear_line(&mut sixth.from).unwrap()["error"].as_str().unwrap().contains("other questions wait"));
        callers.clear();
        assert!(why(here("approve", json!({"id": last["id"], "yes": true}))).contains("the command has ended"));
        wait_until(0);
        // Only Forge asks: words that it didn't seal are never shown.
        assert!(matches!(knock(&store.dir, APP, &line(1, "other")), Knock::Refused(why) if why.contains("another vault key")));
        assert!(matches!(knock(&store.dir, APP, r#"{"nonce":"","question":"","seal":""}"#), Knock::Refused(why) if why.contains("another version")));

        // Nobody answers.
        door(&store, Duration::from_millis(300));
        assert!(why(ask_away(&q).join().unwrap()).contains("nobody answered in time"));
        wait_until(0);

        // Another program at the door: whatever it says, with an answer to another question or without a seal, is a no.
        let old = store.vault.seal(YES, &place("answer", &"a".repeat(32), "{}")).unwrap();
        for said in [json!({"answer": "yes"}), json!({"answer": old}), json!({"yes": true})] {
            made_up(&store, APP, move |_| vec![json!({"waiting": true}), said.clone()]);
            assert!(why(ask_app(&store, &q, WAIT)).contains("counts as a no"));
        }
        made_up(&store, APP, |asked| vec![json!({"waiting": true}), json!({"answer": asked["seal"]})]);
        assert!(why(ask_app(&store, &q, WAIT)).contains("counts as a no"));
        made_up(&store, APP, |_| vec![json!({"waiting": true})]);
        assert!(why(ask_app(&store, &q, WAIT)).contains("closed before anybody answered"));
        std::fs::remove_file(store.dir.join(APP)).unwrap();
        finished();
    }
}
