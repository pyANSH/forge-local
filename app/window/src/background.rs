//! The part that stays: the tray icon, the answers for the window, and what starts with the computer.

use forge::approve::{self, allow_front};
use forge::model::{Store, data_dir, lock_named};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::net::TcpStream;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tray_icon::menu::{Menu, MenuEvent, MenuItem};
use tray_icon::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

pub type Failure = Box<dyn std::error::Error>;

enum Wish {
    Show,
    /// Forge was started again: its window, or this one makes room.
    Again,
    /// The window couldn't open. `true`: Forge was started again for it.
    NoWindow(bool),
    /// The questions that wait for a person are others now. `true`: a new one came.
    Asked(bool),
    Quit,
}

pub fn run(hidden: bool) -> Result<(), Failure> {
    // One that runs unseen would keep the one a person starts later from opening.
    if !approve::has_screen() {
        return Err("Forge's window needs a screen, and there is none here. On a server the command alone does it: forge serve".into());
    }
    let dir = data_dir()?;
    std::fs::create_dir_all(&dir)?;
    // The space keeps it apart from a project's lock.
    let lock = || lock_named(&dir, " app").ok();
    let only_one = match lock() {
        Some(it) => it,
        // Without a wish of a person, there is nothing to do.
        None if hidden => return Ok(()),
        // Forge runs already: it opens its window. When its screen is gone it ends instead, and this one takes its place.
        None => {
            let port: u16 = std::fs::read_to_string(dir.join(approve::APP))?.trim().parse()?;
            allow_front();
            TcpStream::connect(("127.0.0.1", port))?.write_all(b"show\n")?;
            let end = Instant::now() + Duration::from_secs(5);
            loop {
                std::thread::sleep(Duration::from_millis(200));
                match lock() {
                    Some(it) => break it,
                    None if Instant::now() > end => return Ok(()),
                    None => {}
                }
            }
        }
    };
    let door = approve::open_door(&dir, approve::APP)?;
    std::thread::spawn(|| settle().map_err(|e| eprintln!("forge: {e}")));
    let window = Window::default();
    let told = window.tell.clone();
    let mut tray = None;
    let _held = only_one;
    wait_for_wishes(
        move |wish: Tell| {
            told.set(wish.clone()).ok();
            let (knock, asked) = (wish.clone(), wish.clone());
            approve::on_change(move |new| asked(Wish::Asked(new)));
            approve::wait_at(door, move || knock(Wish::Again));
            // A desktop without a place for such icons: Forge opens when it is started again.
            tray_icon(wish).map_err(|e| eprintln!("forge: no icon beside the clock: {e}")).ok()
        },
        move |wish, icon| {
            tray = icon.or(tray.take());
            match wish {
                Some(Wish::Quit) => {
                    window.close();
                    tray.take();
                    return false;
                }
                Some(Wish::Show) => window.show(false),
                Some(Wish::Again) => window.show(true),
                Some(Wish::NoWindow(again)) => {
                    approve::no_window();
                    if again {
                        tray.take();
                        return false;
                    }
                }
                Some(Wish::Asked(new)) => window.asked(new),
                None if !hidden => window.show(false),
                None => {}
            }
            true
        },
    )
}

type Tell = Arc<dyn Fn(Wish) + Send + Sync>;

/// Begins with `first`, then hands every wish to `each` until that says to stop.
#[cfg(target_os = "linux")]
fn wait_for_wishes(first: impl FnOnce(Tell) -> Option<TrayIcon>, mut each: impl FnMut(Option<Wish>, Option<TrayIcon>) -> bool) -> Result<(), Failure> {
    let (tell, hear) = std::sync::mpsc::channel();
    let tray = first(Arc::new(move |wish| { tell.send(wish).ok(); }));
    each(None, tray);
    while let Ok(wish) = hear.recv() {
        if !each(Some(wish), None) {
            break;
        }
    }
    Ok(())
}

/// Windows and macOS give the clicks on the icon only to a program with an event loop.
#[cfg(not(target_os = "linux"))]
fn wait_for_wishes(first: impl FnOnce(Tell) -> Option<TrayIcon> + 'static, mut each: impl FnMut(Option<Wish>, Option<TrayIcon>) -> bool + 'static) -> Result<(), Failure> {
    use tao::event::{Event, StartCause};
    use tao::event_loop::{ControlFlow, EventLoopBuilder};
    #[allow(unused_mut)]
    let mut events = EventLoopBuilder::<Wish>::with_user_event().build();
    #[cfg(target_os = "macos")]
    {
        use tao::platform::macos::{ActivationPolicy, EventLoopExtMacOS};
        events.set_activation_policy(ActivationPolicy::Accessory);
    }
    let proxy = Mutex::new(events.create_proxy());
    let tell: Tell = Arc::new(move |wish| { proxy.lock().unwrap_or_else(|e| e.into_inner()).send_event(wish).ok(); });
    let mut first = Some(first);
    events.run(move |event, _, flow| {
        *flow = ControlFlow::Wait;
        let on = match event {
            Event::NewEvents(StartCause::Init) => {
                let tray = first.take().and_then(|first| first(tell.clone()));
                each(None, tray)
            }
            Event::UserEvent(wish) => each(Some(wish), None),
            _ => true,
        };
        if !on {
            *flow = ControlFlow::Exit;
        }
    })
}

fn tray_icon(wish: Tell) -> Result<TrayIcon, Failure> {
    let open = MenuItem::with_id("open", "Open Forge", true, None);
    let quit = MenuItem::with_id("quit", "Quit (projects keep running)", true, None);
    let menu = Menu::with_items(&[&open, &quit])?;
    let clicked = wish.clone();
    MenuEvent::set_event_handler(Some(Arc::new(move |e: MenuEvent| wish(if e.id == "quit" { Wish::Quit } else { Wish::Show }))));
    TrayIconEvent::set_event_handler(Some(move |e| {
        if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = e {
            clicked(Wish::Show);
        }
    }));
    let icon = tray_icon::Icon::from_rgba(crate::ui::ICON.to_vec(), 64, 64)?;
    Ok(TrayIconBuilder::new().with_tooltip("Forge").with_menu_on_left_click(false).with_icon(icon).with_menu(Box::new(menu)).build()?)
}

/// What Forge puts in order when it starts.
fn settle() -> Result<(), Failure> {
    #[cfg(target_os = "linux")]
    if !cfg!(debug_assertions) {
        crate::command::refresh().map_err(|e| eprintln!("forge: {e}")).ok();
    }
    let mut store = Store::open()?;
    // First of all, so nothing that fails below keeps it from being known.
    approve::app_runs(&mut store).map_err(|e| format!("{e:#}"))?;
    // On Windows the installer does this.
    if !cfg!(any(debug_assertions, windows)) && !store.state.settings.starts_with_computer {
        let program = std::env::current_exe()?;
        let start = auto_launch::AutoLaunchBuilder::new().set_app_name("Forge").set_app_path(&program.to_string_lossy()).set_args(&["--hidden"]).build()?;
        start.enable()?;
        store.change(|s, _| { s.settings.starts_with_computer = true; Ok(()) })?;
    }
    if store.state.settings.devices {
        forge::link::listen()?;
    }
    forge::link::open_again(&store);
    forge::link::follow();
    forge::share::close_expired(&mut store).ok();
    // After an update or a restart of the computer, running projects need their keepers again.
    for project in store.state.projects.keys().filter(|p| forge::run::current(&store, p).is_ok()) {
        forge::keep::spawn(project)?;
    }
    Ok(())
}

/// The window's own process, when it is open.
#[derive(Default)]
struct Window {
    open: Arc<Mutex<Option<Open>>>,
    tell: Arc<OnceLock<Tell>>,
}
struct Open {
    process: Arc<Mutex<Child>>,
    to: Arc<Mutex<ChildStdin>>,
}

impl Window {
    /// `again`: because Forge was started again.
    fn show(&self, again: bool) {
        allow_front();
        let mut open = self.open.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(o) = open.as_mut()
            && matches!(o.process.lock().unwrap_or_else(|e| e.into_inner()).try_wait(), Ok(None))
            && tell(&o.to, &json!({"show": true}))
        {
            return;
        }
        let wish = self.tell.clone();
        let failed = move || {
            if let Some(tell) = wish.get() {
                tell(Wish::NoWindow(again));
            }
        };
        match start_window(failed) {
            Ok(o) => *open = Some(o),
            Err(e) => say_problem(&e),
        }
    }

    /// Tells the window which questions wait, as `{"approvals": […]}`. A new one opens it.
    fn asked(&self, new: bool) {
        if new {
            self.show(false);
        }
        if let Some(o) = self.open.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            tell(&o.to, &json!({"approvals": approve::waiting(true)}));
        }
    }

    fn close(&self) {
        if let Some(o) = self.open.lock().unwrap_or_else(|e| e.into_inner()).take() {
            let mut process = o.process.lock().unwrap_or_else(|e| e.into_inner());
            process.kill().ok();
            process.wait().ok();
        }
    }
}

/// `failed`: it ended before it was open, without a screen for example.
fn start_window(failed: impl FnOnce() + Send + 'static) -> Result<Open, Failure> {
    let mut process = Command::new(std::env::current_exe()?).arg("--window").stdin(Stdio::piped()).stdout(Stdio::piped()).spawn()?;
    let to = Arc::new(Mutex::new(process.stdin.take().ok_or("stdin")?));
    let from = BufReader::new(process.stdout.take().ok_or("stdout")?);
    let back = to.clone();
    let process = Arc::new(Mutex::new(process));
    let ended = process.clone();
    std::thread::spawn(move || {
        let mut opened = false;
        for line in from.lines().map_while(Result::ok) {
            // It asks for what it shows as soon as it is there.
            opened = true;
            let Ok(asked) = serde_json::from_str::<Value>(&line) else { continue };
            let back = back.clone();
            // One slow answer never holds up the others.
            std::thread::spawn(move || {
                let said = match answer(asked["computer"].as_str(), asked["op"].as_str().unwrap_or_default(), &asked["args"]) {
                    Ok(value) => json!({"id": asked["id"], "ok": value}),
                    Err(error) => json!({"id": asked["id"], "error": error}),
                };
                tell(&back, &said);
            });
        }
        // The window is gone.
        let how = ended.lock().unwrap_or_else(|e| e.into_inner()).wait();
        if !opened && !how.is_ok_and(|h| h.success()) {
            failed();
        }
    });
    Ok(Open { process, to })
}

fn tell(to: &Mutex<ChildStdin>, what: &Value) -> bool {
    let mut to = to.lock().unwrap_or_else(|e| e.into_inner());
    writeln!(to, "{what}").and_then(|_| to.flush()).is_ok()
}

fn answer(computer: Option<&str>, op: &str, args: &Value) -> Result<Value, String> {
    if op == "open_page" {
        return open_page(args["url"].as_str().unwrap_or_default()).map(|_| Value::Null).map_err(|e| e.to_string());
    }
    if op == "terminal" && computer.is_none() {
        return open_terminal(args).map(|_| Value::Null).map_err(|e| e.to_string());
    }
    if op == "command" && computer.is_none() {
        return match args["on"].as_bool() {
            Some(on) => crate::command::set(on).map(|_| Value::Null),
            None => Ok(json!(crate::command::look())),
        };
    }
    // Exported values are saved on this device, wherever they came from.
    if op == "save_file" {
        return save_file(args).map_err(|e| e.to_string());
    }
    forge::api::from_window(computer, op, args).map_err(|e| format!("{e:#}"))
}

/// A file only its owner can read, where the drive can do that. One that is there already stays, unless `replace` says so.
fn save_file(args: &Value) -> Result<Value, Failure> {
    let given = args["path"].as_str().unwrap_or_default();
    let path = match given.strip_prefix("~/").zip(std::env::home_dir()) {
        Some((rest, home)) => home.join(rest),
        None => std::path::PathBuf::from(given),
    };
    if given.is_empty() || !path.is_absolute() {
        return Err("give the whole path of the file".into());
    }
    if path.exists() && args["replace"] != true {
        return Ok(json!({"exists": true}));
    }
    let private = forge::dotenv::write(&path, args["text"].as_str().unwrap_or_default()).map_err(|e| format!("{e:#}"))?;
    Ok(json!({"saved": format!("{}{}", path.display(), forge::dotenv::readable(private))}))
}

/// Web pages only: a link must never open a program.
fn open_page(url: &str) -> Result<(), Failure> {
    if !(url.starts_with("http://") || url.starts_with("https://")) || url.contains(|c: char| c.is_whitespace() || c.is_control() || c == '"') {
        return Err("that isn't a web page".into());
    }
    let (program, first): (&str, &[&str]) = if cfg!(windows) {
        ("rundll32", &["url.dll,FileProtocolHandler"])
    } else if cfg!(target_os = "macos") {
        ("open", &[])
    } else {
        ("xdg-open", &[])
    };
    let mut browser = Command::new(program).args(first).arg(url).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()?;
    std::thread::spawn(move || browser.wait());
    Ok(())
}

/// A terminal with a Forge shell, as `shell_command` gave it. Only Forge itself opens there, never another program.
fn open_terminal(args: &Value) -> Result<(), Failure> {
    let own = forge::keep::program()?.display().to_string();
    let words: Vec<String> = args["args"].as_array().into_iter().flatten().filter_map(|w| w.as_str().map(String::from)).collect();
    if args["program"].as_str() != Some(own.as_str()) || words.first().map(String::as_str) != Some("shell") {
        return Err("only a Forge shell opens in a terminal".into());
    }
    forge::helper::in_terminal(&data_dir()?, &own, &words)?;
    Ok(())
}

/// A person who double-clicked the icon sees no terminal. Where nobody sees the message, it would wait for a click for good.
pub fn say_problem(_error: &Failure) {
    #[cfg(windows)]
    if approve::has_screen() {
        #[link(name = "user32")]
        unsafe extern "system" {
            fn MessageBoxW(owner: *const u8, text: *const u16, title: *const u16, kind: u32) -> i32;
        }
        let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
        let (text, title) = (wide(&format!("Forge couldn't open: {_error}")), wide("Forge"));
        // SAFETY: both texts end in a zero and live until the call returns.
        unsafe { MessageBoxW(std::ptr::null(), text.as_ptr(), title.as_ptr(), 0x10) };
    }
}
