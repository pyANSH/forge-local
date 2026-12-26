//! The connection between paired devices. Both sides prove who they are with their own key (Noise IK); a new device
//! also needs the one-time code from the computer's screen. Everything is encrypted from end to end, so it doesn't
//! matter who else is on the network.

use crate::model::{Computer, Device, State, Store, Way};
use crate::vault::{Vault, hex, random, unhex};
use crate::{api, net};
use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use snow::{Builder, HandshakeState, StatelessTransportState};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, Shutdown, SocketAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Once, mpsc};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const PAIR: u8 = 1;
const TALK: u8 = 2;
const PIECE: usize = 16 * 1024;
const LONGEST_REQUEST: u64 = 4 * 1024 * 1024;
const LONGEST_ANSWER: u64 = 32 * 1024 * 1024;
const MOST_CONNECTIONS: usize = 512;
/// How long a whole greeting may take, however slowly its bytes come in.
const GREETING: Duration = Duration::from_secs(10);

/// FORGE_PORT is for tests.
pub fn port() -> u16 {
    std::env::var("FORGE_PORT").ok().and_then(|p| p.parse().ok()).unwrap_or(41330)
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

struct Keys {
    private: Vec<u8>,
    public: String,
}

/// This device's own key, made the first time it is needed.
fn identity(store: &mut Store) -> Result<Keys> {
    if store.state.identity.is_none() {
        let pair = Builder::new(pattern(TALK).parse()?).generate_keypair()?;
        let text = format!("{}:{}", hex(&pair.private), hex(&pair.public));
        store.change(|s, vault| {
            if s.identity.is_none() {
                s.identity = Some(vault.seal(&text, "identity")?);
            }
            Ok(())
        })?;
    }
    let text = store.vault.unseal(store.state.identity.as_deref().context("identity")?, "identity")?;
    let (private, public) = text.split_once(':').context("identity")?;
    Ok(Keys { private: unhex(private).context("identity")?, public: public.into() })
}

fn pattern(kind: u8) -> &'static str {
    if kind == PAIR { "Noise_IKpsk2_25519_ChaChaPoly_BLAKE2s" } else { "Noise_IK_25519_ChaChaPoly_BLAKE2s" }
}

struct In {
    stream: TcpStream,
    noise: Arc<StatelessTransportState>,
    count: u64,
    plain: Vec<u8>,
    at: usize,
}

struct Out {
    stream: TcpStream,
    noise: Arc<StatelessTransportState>,
    count: u64,
}

fn bad(what: impl std::fmt::Display) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, what.to_string())
}

/// Notices within a minute that the other side is gone: a laptop that fell asleep doesn't say goodbye.
fn watch(stream: &TcpStream) -> io::Result<()> {
    let every = socket2::TcpKeepalive::new().with_time(Duration::from_secs(20)).with_interval(Duration::from_secs(5));
    let socket = socket2::SockRef::from(stream);
    // Linux doesn't look any more while something it sent is unanswered, and then waits a quarter of an hour.
    #[cfg(any(target_os = "linux", target_os = "android"))]
    socket.set_tcp_user_timeout(Some(Duration::from_secs(40)))?;
    socket.set_tcp_keepalive(&every)
}

fn send(stream: &mut TcpStream, bytes: &[u8]) -> io::Result<()> {
    let mut frame = u16::try_from(bytes.len()).map_err(bad)?.to_be_bytes().to_vec();
    frame.extend_from_slice(bytes);
    stream.write_all(&frame)
}

fn receive(stream: &mut TcpStream) -> io::Result<Vec<u8>> {
    let mut length = [0; 2];
    stream.read_exact(&mut length)?;
    let mut bytes = vec![0; u16::from_be_bytes(length).into()];
    stream.read_exact(&mut bytes)?;
    Ok(bytes)
}

impl Read for In {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        while self.at == self.plain.len() {
            let sealed = match receive(&mut self.stream) {
                Ok(sealed) => sealed,
                Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(0),
                Err(e) => return Err(e),
            };
            let mut plain = vec![0; sealed.len()];
            let n = self.noise.read_message(self.count, &sealed, &mut plain).map_err(bad)?;
            self.count += 1;
            plain.truncate(n);
            (self.plain, self.at) = (plain, 0);
        }
        let n = into.len().min(self.plain.len() - self.at);
        into[..n].copy_from_slice(&self.plain[self.at..self.at + n]);
        self.at += n;
        Ok(n)
    }
}

impl Write for Out {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let piece = &bytes[..bytes.len().min(PIECE)];
        let mut sealed = vec![0; piece.len() + 16];
        let n = self.noise.write_message(self.count, piece, &mut sealed).map_err(bad)?;
        self.count += 1;
        send(&mut self.stream, &sealed[..n])?;
        Ok(piece.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        self.stream.flush()
    }
}

struct Channel {
    input: BufReader<In>,
    output: Out,
}

impl Channel {
    fn new(stream: TcpStream, noise: HandshakeState) -> Result<Self> {
        let noise = Arc::new(noise.into_stateless_transport_mode()?);
        let input = In { stream: stream.try_clone()?, noise: noise.clone(), count: 0, plain: vec![], at: 0 };
        Ok(Self { input: BufReader::new(input), output: Out { stream, noise, count: 0 } })
    }
    fn say(&mut self, message: &Value) -> Result<()> {
        let mut line = serde_json::to_vec(message)?;
        line.push(b'\n');
        Ok(self.output.write_all(&line)?)
    }
    /// None: the other side is done.
    fn hear(&mut self, longest: u64) -> Result<Option<Value>> {
        let mut line = Vec::new();
        (&mut self.input).take(longest).read_until(b'\n', &mut line)?;
        if line.is_empty() {
            return Ok(None);
        }
        if line.pop() != Some(b'\n') {
            bail!("the message was cut off or is too long");
        }
        Ok(Some(serde_json::from_slice(&line)?))
    }
    fn wait_at_most(&self, time: Option<Duration>) -> Result<()> {
        Ok(self.output.stream.set_read_timeout(time)?)
    }
    /// Passes bytes both ways until either side ends.
    fn join(self, other: TcpStream) -> Result<()> {
        let Self { mut input, mut output } = self;
        input.get_ref().stream.set_read_timeout(None)?;
        // A paused download may wait as long as it likes.
        input.get_ref().stream.set_write_timeout(None)?;
        let (mut from, mut to) = (other.try_clone()?, other);
        let own = output.stream.try_clone()?;
        // One side can be done while the other still sends. A broken connection ends both.
        let how = |copied: io::Result<u64>| if copied.is_ok() { Shutdown::Write } else { Shutdown::Both };
        let back = std::thread::spawn(move || {
            let copied = io::copy(&mut from, &mut output);
            output.stream.shutdown(how(copied)).ok();
        });
        let copied = io::copy(&mut input, &mut to);
        to.shutdown(how(copied)).ok();
        back.join().ok();
        own.shutdown(Shutdown::Both).ok();
        Ok(())
    }
}

// ---- the computer that is controlled ----

/// Ends in a colon, so nothing else that Forge seals has this place.
const OFFER: &str = "pairing code:";

/// The code that waits for a device. It is in Forge's file, sealed, because the program that makes it (a command) need
/// not be the one that devices connect to (the app beside the clock).
fn waiting_code(state: &State, vault: &Vault, now: u64) -> Option<[u8; 32]> {
    let text = vault.unseal(state.offer.as_ref()?, OFFER).ok()?;
    let (until, code) = text.split_once(' ')?;
    (until.parse::<u64>().ok()? > now).then(|| unhex(code)?.try_into().ok()).flatten()
}

/// Ties a device's entry to its key. Ends in a colon, so nothing else that Forge seals has this place.
fn paired_place(device: &str) -> String {
    format!("paired device {device}:")
}

/// Whether this Forge itself let the device in. A paired device counts as the person here, so an entry that somebody
/// wrote into the file by hand is worth nothing.
pub fn is_paired(store: &Store, device: &str) -> bool {
    store.state.devices.get(device).is_some_and(|d| store.vault.unseal(&d.sealed, &paired_place(device)).is_ok())
}

/// Paired devices reach this very process, so what waits in here is seen there.
pub fn has_devices(store: &Store) -> bool {
    *LISTENING.lock().unwrap_or_else(|e| e.into_inner()) && store.state.settings.devices && store.state.devices.keys().any(|d| is_paired(store, d))
}

/// Seals the entries from before that was done: whenever a Forge begins to wait for devices, until the app ran with this
/// data for the first time. An unsealed one that comes after that is worth nothing.
pub fn seal_devices(state: &mut State, vault: &Vault) -> Result<()> {
    if !state.settings.app.is_empty() {
        return Ok(());
    }
    state.devices.iter_mut().filter(|(_, d)| d.sealed.is_empty()).try_for_each(|(key, d)| { d.sealed = vault.seal("yes", &paired_place(key))?; Ok(()) })
}
static LISTENING: Mutex<bool> = Mutex::new(false);
static OPEN: AtomicUsize = AtomicUsize::new(0);

/// A text for the new device's camera. It works once, for ten minutes.
pub fn offer(store: &mut Store) -> Result<String> {
    if !store.state.settings.devices {
        bail!("switch device access on first");
    }
    let addresses = net::addresses();
    if addresses.is_empty() {
        bail!("this computer is neither on Tailscale nor on a home network");
    }
    if let Err(error) = listen() {
        // The app beside the clock has the port, and lets the device in.
        if crate::model::lock_named(&crate::model::data_dir()?, " app").is_ok() {
            return Err(error);
        }
    }
    let code = random::<32>()?;
    let text = format!("forge:{}/{}/{}/{}/{}", identity(store)?.public, hex(&code), port(), addresses.join(","), hex(net::own_name().as_bytes()));
    store.change(|s, vault| { s.offer = Some(vault.seal(&format!("{} {}", now() + 600, hex(&code)), OFFER)?); Ok(()) })?;
    Ok(text)
}

/// Waits for paired devices in the background, as long as device access is on.
pub fn listen() -> Result<()> {
    let mut listening = LISTENING.lock().unwrap_or_else(|e| e.into_inner());
    if *listening {
        return Ok(());
    }
    let listener = TcpListener::bind(("0.0.0.0", port())).with_context(|| format!("port {} is in use, so devices can't connect", port()))?;
    let mut store = Store::open()?;
    if store.state.devices.values().any(|d| d.sealed.is_empty()) {
        store.change(seal_devices)?;
    }
    *listening = true;
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            match Store::open() {
                Ok(s) if !s.state.settings.devices => break,
                Ok(_) => {}
                // It can fail for a moment. That lets nobody in, but the next one may knock again.
                Err(_) => continue,
            }
            if OPEN.fetch_add(1, Ordering::SeqCst) >= MOST_CONNECTIONS {
                OPEN.fetch_sub(1, Ordering::SeqCst);
                continue;
            }
            std::thread::spawn(move || {
                // A stranger learns nothing from a refusal, not even that this is Forge.
                welcome(stream).ok();
                OPEN.fetch_sub(1, Ordering::SeqCst);
            });
        }
        *LISTENING.lock().unwrap_or_else(|e| e.into_inner()) = false;
    });
    Ok(())
}

/// Makes the listener notice that device access was switched off.
pub fn nudge() {
    TcpStream::connect_timeout(&SocketAddr::from(([127, 0, 0, 1], port())), Duration::from_secs(1)).ok();
}

/// A connection from another device, from its greeting to its end.
struct Guest {
    stream: TcpStream,
    /// See `net::way_in`.
    way: String,
    came: Instant,
    /// Its key, once that is proved.
    device: Option<String>,
}

impl Guest {
    /// Without a store nobody can look, so a paired device stays.
    fn may_stay(&self, store: Option<&Store>) -> bool {
        match (&self.device, store) {
            (None, _) => self.came.elapsed() < GREETING,
            (Some(device), Some(store)) => is_welcome(store, device, &self.way),
            (Some(_), None) => true,
        }
    }
}

/// Device access can be switched off, a home network taken back and a device removed while it is connected.
fn is_welcome(store: &Store, device: &str, way: &str) -> bool {
    store.state.settings.devices && net::still_open(&store.state.settings, way) && is_paired(store, device)
}

static GUESTS: Mutex<BTreeMap<u64, Guest>> = Mutex::new(BTreeMap::new());

fn guests() -> MutexGuard<'static, BTreeMap<u64, Guest>> {
    GUESTS.lock().unwrap_or_else(|e| e.into_inner())
}

/// A guest's place in the list, for as long as it is connected.
struct Seat(u64);

impl Seat {
    fn take(stream: &TcpStream, way: String) -> Result<Self> {
        static LOOK: Once = Once::new();
        LOOK.call_once(|| drop(std::thread::spawn(show_out)));
        let guest = Guest { stream: stream.try_clone()?, way, came: Instant::now(), device: None };
        let mut all = guests();
        let number = all.keys().next_back().map_or(0, |last| last + 1);
        all.insert(number, guest);
        Ok(Self(number))
    }
    fn belongs_to(&self, device: &str) {
        if let Some(guest) = guests().get_mut(&self.0) {
            guest.device = Some(device.into());
        }
    }
}

impl Drop for Seat {
    fn drop(&mut self) {
        guests().remove(&self.0);
    }
}

/// Ends the connections of those that may not stay, also in the middle of an answer or of an app's page.
fn show_out() {
    loop {
        std::thread::sleep(Duration::from_secs(2));
        let all = guests();
        if all.is_empty() {
            continue;
        }
        // Read while the list stands still, so a device that was paired just now is in it.
        let store = Store::open().ok();
        for guest in all.values().filter(|g| !g.may_stay(store.as_ref())) {
            guest.stream.shutdown(Shutdown::Both).ok();
        }
    }
}

fn welcome(mut stream: TcpStream) -> Result<()> {
    let mut store = Store::open()?;
    let way = net::way_in(&store.state.settings, stream.peer_addr()?.ip(), stream.local_addr()?.ip()).context("not from here")?;
    let seat = Seat::take(&stream, way.clone())?;
    stream.set_nodelay(true)?;
    watch(&stream)?;
    stream.set_read_timeout(Some(GREETING))?;
    stream.set_write_timeout(Some(Duration::from_secs(60)))?;
    let mut kind = [0];
    stream.read_exact(&mut kind)?;
    let keys = identity(&mut store)?;
    let code = match kind[0] {
        TALK => None,
        PAIR => Some(waiting_code(&store.state, &store.vault, now()).context("no code is waiting")?),
        _ => bail!("unknown greeting"),
    };
    let mut builder = Builder::new(pattern(kind[0]).parse()?).prologue(&kind)?.local_private_key(&keys.private)?;
    if let Some(code) = &code {
        builder = builder.psk(2, code)?;
    }
    let mut noise = builder.build_responder()?;
    let mut scratch = [0; 1024];
    noise.read_message(&receive(&mut stream)?, &mut scratch)?;
    let device = hex(noise.get_remote_static().context("no key")?);
    if code.is_none() && !is_paired(&store, &device) {
        bail!("not paired");
    }
    let n = noise.write_message(&[], &mut scratch)?;
    send(&mut stream, &scratch[..n])?;
    let mut channel = Channel::new(stream, noise)?;
    if let Some(code) = code {
        // Only now is it certain that the other side knows the code: this message opens only with it.
        let hello = channel.hear(LONGEST_REQUEST)?.context("nothing was said")?;
        let name: String = hello["name"].as_str().unwrap_or("device").chars().filter(|c| !c.is_control()).take(40).collect();
        store.change(|s, vault| {
            // Looked at again under the lock, so of two devices with the same code only one gets in.
            if waiting_code(s, vault, now()) != Some(code) {
                bail!("the code was used already");
            }
            s.offer = None;
            let sealed = vault.seal("yes", &paired_place(&device))?;
            Ok(s.devices.insert(device.clone(), Device { name, added: now(), seen: now(), sealed }))
        })?;
        seat.belongs_to(&device);
        return channel.say(&json!({"ok": {"name": net::own_name(), "addresses": net::addresses()}}));
    }
    seat.belongs_to(&device);
    if store.state.devices.get(&device).is_some_and(|d| d.seen + 60 < now()) {
        store.change(|s, _| {
            if let Some(d) = s.devices.get_mut(&device) {
                d.seen = now();
            }
            Ok(())
        })?;
    }
    let device_name = store.state.devices.get(&device).map_or("a paired device".into(), |d| format!("the paired device {}", d.name));
    channel.wait_at_most(Some(Duration::from_secs(90)))?;
    while let Some(request) = channel.hear(LONGEST_REQUEST)? {
        if !is_welcome(&Store::open()?, &device, &way) {
            bail!("not welcome any more");
        }
        let (op, args) = (request["op"].as_str().unwrap_or_default(), &request["args"]);
        if op == "forward" {
            return match forward(args) {
                Ok(app) => {
                    channel.say(&json!({"ok": true}))?;
                    channel.join(app)
                }
                Err(error) => channel.say(&json!({"error": format!("{error:#}")})),
            };
        }
        channel.say(&match api::from_paired(&device_name, op, args) {
            Ok(answer) => json!({"ok": answer}),
            Err(error) => json!({"error": format!("{error:#}")}),
        })?;
    }
    Ok(())
}

/// Only to the browser ports of a project that is running, never to anything else on this computer.
fn forward(args: &Value) -> Result<TcpStream> {
    let store = Store::open()?;
    let port = args["port"].as_u64().and_then(|p| u16::try_from(p).ok()).context("port")?;
    if !is_open(&store, args["project"].as_str().context("project")?, port)? {
        bail!("that port isn't open");
    }
    let stream = TcpStream::connect_timeout(&SocketAddr::from(([127, 0, 0, 1], port)), Duration::from_secs(5))?;
    stream.set_nodelay(true)?;
    Ok(stream)
}

/// A page opens many connections at once, and asking Docker takes a moment, so its answer counts for three seconds.
fn is_open(store: &Store, project: &str, port: u16) -> Result<bool> {
    static KNOWN: Mutex<BTreeMap<String, (Instant, Vec<u16>)>> = Mutex::new(BTreeMap::new());
    let mut known = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    if known.get(project).is_some_and(|(at, open)| at.elapsed() < Duration::from_secs(3) && open.contains(&port)) {
        return Ok(true);
    }
    known.remove(project);
    let open: Vec<u16> = api::ports(store, project)?.iter().map(|p| p.outside).collect();
    let found = open.contains(&port);
    known.insert(project.into(), (Instant::now(), open));
    Ok(found)
}

// ---- the device that controls ----

/// Greets every address at once and keeps the first one that accepts: a computer may answer on its home address and
/// still let this device in only through Tailscale.
fn open(store: &mut Store, kind: u8, computer: &str, addresses: &[String], code: Option<[u8; 32]>) -> Result<Channel> {
    let private = identity(store)?.private;
    let theirs = unhex(computer).filter(|k| k.len() == 32).context("that isn't a computer's key")?;
    let (found, first) = mpsc::channel();
    for address in addresses {
        let (found, address, private, theirs) = (found.clone(), address.clone(), private.clone(), theirs.clone());
        std::thread::spawn(move || found.send(greet(kind, &address, &private, &theirs, code.as_ref())));
    }
    drop(found);
    let mut refused = false;
    for answer in first {
        match answer {
            Ok(Some(channel)) => return Ok(channel),
            Ok(None) => refused = true,
            Err(_) => {}
        }
    }
    bail!(match (refused, kind) {
        (true, PAIR) => "the code doesn't work any more. Show a new one on the computer.",
        (true, _) => "it refused this device. Pair it again, or check that both are on Tailscale or on the home Wi-Fi.",
        _ => return Err(anyhow::anyhow!(net::silence(addresses))),
    })
}

/// None: something answered, but it isn't that computer or doesn't want this device.
fn greet(kind: u8, address: &str, private: &[u8], theirs: &[u8], code: Option<&[u8; 32]>) -> Result<Option<Channel>> {
    let to = address.to_socket_addrs()?.find(SocketAddr::is_ipv4).context("no address")?;
    let mut stream = TcpStream::connect_timeout(&to, Duration::from_secs(8))?;
    stream.set_nodelay(true)?;
    watch(&stream)?;
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    stream.set_write_timeout(Some(Duration::from_secs(60)))?;
    let prologue = [kind];
    let mut builder = Builder::new(pattern(kind).parse()?).prologue(&prologue)?.local_private_key(private)?.remote_public_key(theirs)?;
    if let Some(code) = code {
        builder = builder.psk(2, code)?;
    }
    let mut noise = builder.build_initiator()?;
    let mut scratch = [0; 1024];
    let n = noise.write_message(&[], &mut scratch)?;
    let accepted = stream.write_all(&prologue).and_then(|()| send(&mut stream, &scratch[..n])).and_then(|()| receive(&mut stream));
    let Ok(answer) = accepted else { return Ok(None) };
    if noise.read_message(&answer, &mut scratch).is_err() {
        return Ok(None);
    }
    Channel::new(stream, noise).map(Some)
}

fn answer(channel: &mut Channel) -> Result<Value> {
    let mut message = channel.hear(LONGEST_ANSWER)?.context("the connection ended")?;
    if let Some(error) = message["error"].as_str() {
        bail!("{error}");
    }
    Ok(message["ok"].take())
}

/// `text` comes from the other computer's screen. Returns the computer's key.
pub fn pair(store: &mut Store, text: &str, own_name: &str) -> Result<String> {
    let wrong = "that isn't a Forge pairing code";
    let parts: Vec<&str> = text.trim().strip_prefix("forge:").context(wrong)?.split('/').collect();
    let [key, code, port, addresses, name] = parts[..] else { bail!(wrong) };
    let port: u16 = port.parse().context(wrong)?;
    let code: [u8; 32] = unhex(code).and_then(|c| c.try_into().ok()).context(wrong)?;
    let with_port = |a: &str| format!("{a}:{port}");
    let addresses: Vec<String> = addresses.split(',').map(with_port).collect();
    let mut channel = open(store, PAIR, key, &addresses, Some(code))?;
    channel.say(&json!({"name": own_name}))?;
    answer(&mut channel)?;
    let name = unhex(name).and_then(|n| String::from_utf8(n).ok()).unwrap_or_else(|| "computer".into());
    let key = key.to_lowercase();
    store.change(|s, _| {
        let before = s.computers.remove(&key).unwrap_or(Computer { name: String::new(), addresses: vec![], open: BTreeMap::new(), sync: true, synced: BTreeMap::new(), closed: BTreeSet::new() });
        s.computers.insert(key.clone(), Computer { name, addresses, ..before });
        Ok(())
    })?;
    Ok(key)
}

fn dial(store: &mut Store, computer: &str) -> Result<Channel> {
    let c = store.state.computers.get(computer).context("that computer isn't paired")?.clone();
    open(store, TALK, computer, &c.addresses, None).with_context(|| c.name)
}

pub fn ask(store: &mut Store, computer: &str, op: &str, args: &Value) -> Result<Value> {
    let mut channel = dial(store, computer)?;
    channel.wait_at_most(Some(Duration::from_secs(60)))?;
    channel.say(&json!({"op": op, "args": args}))?;
    answer(&mut channel)
}

/// Its addresses change when a router hands out new ones, so the newest are kept after every visit.
pub fn remember(store: &mut Store, computer: &str, name: &str, addresses: Vec<String>) -> Result<()> {
    let Some(known) = store.state.computers.get(computer) else { return Ok(()) };
    let port = known.addresses.first().and_then(|a| a.rsplit(':').next()).unwrap_or("41330").to_string();
    let mut addresses: Vec<String> = addresses.into_iter().map(|a| format!("{a}:{port}")).collect();
    // The older ones may work again later.
    let older: Vec<String> = known.addresses.iter().filter(|a| !addresses.contains(a)).cloned().collect();
    addresses.extend(older);
    addresses.truncate(6);
    if addresses.is_empty() || (known.addresses == addresses && known.name == name) {
        return Ok(());
    }
    store.change(|s, _| {
        if let Some(c) = s.computers.get_mut(computer) {
            (c.name, c.addresses) = (name.into(), addresses);
        }
        Ok(())
    })
}

// ---- apps of the other computer, open on this device ----

/// A project of another computer.
type Far = (String, String);

struct Opened {
    way: Way,
    /// The port on this device: the app's own number, unless another program has it.
    port: u16,
    /// The program that has the app's own number.
    by: Option<String>,
    closed: Arc<AtomicBool>,
}
static OPENED: Mutex<BTreeMap<Far, Vec<Opened>>> = Mutex::new(BTreeMap::new());

fn opened() -> MutexGuard<'static, BTreeMap<Far, Vec<Opened>>> {
    OPENED.lock().unwrap_or_else(|e| e.into_inner())
}

/// Opens every app of a project here, each under its own number, so pages that call `localhost` work unchanged. They
/// stay open, also after a restart, until `close_here`. Returns what the user should know, if anything.
pub fn bring_here(store: &mut Store, computer: &str, project: &str) -> Result<Vec<String>> {
    let ways = ways(store, computer, project)?;
    // The user asks for this one now, so others make room.
    let (notes, closed) = lead(computer, project, &ways, |_| false);
    for (computer, project) in closed {
        keep_open(store, &computer, &project, None)?;
    }
    store.change(|s, _| {
        if let Some(c) = s.computers.get_mut(computer) {
            c.closed.remove(project);
            c.synced.remove(project);
        }
        Ok(())
    })?;
    keep_open(store, computer, project, Some(ways))?;
    Ok(notes)
}

fn ways(store: &mut Store, computer: &str, project: &str) -> Result<Vec<Way>> {
    Ok(serde_json::from_value(ask(store, computer, "ports", &json!({"project": project}))?)?)
}

fn keep_open(store: &mut Store, computer: &str, project: &str, ways: Option<Vec<Way>>) -> Result<()> {
    let Some(c) = store.state.computers.get(computer) else { return Ok(()) };
    let synced = c.synced.contains_key(project);
    if (if synced { &c.synced } else { &c.open }).get(project) == ways.as_ref() {
        return Ok(());
    }
    store.change(|s, _| {
        if let Some(c) = s.computers.get_mut(computer) {
            let kept = if synced { &mut c.synced } else { &mut c.open };
            match ways {
                Some(ways) => kept.insert(project.into(), ways),
                None => kept.remove(project),
            };
        }
        Ok(())
    })
}

/// After a restart. That computer isn't asked: it may be off now and come back later.
pub fn open_again(store: &Store) {
    for (far, ways) in wanted(&store.state) {
        lead(&far.0, &far.1, &ways, |_| true);
    }
}

fn wanted(state: &State) -> Vec<(Far, Vec<Way>)> {
    let all = state.computers.iter().flat_map(|(key, c)| c.open.iter().chain(&c.synced).map(move |(project, ways)| ((key.clone(), project.clone()), ways.clone())));
    let mut all: Vec<_> = all.collect();
    // Of two that use the same number, the one that has it at home gets it here too.
    all.sort_by_key(|(_, ways)| ways.iter().any(|w| w.inside != w.outside));
    all
}

/// Gives notes for the user, and the projects that had to make room. `stays`: which projects never have to.
fn lead(computer: &str, project: &str, ways: &[Way], stays: impl Fn(&Far) -> bool) -> (Vec<String>, Vec<Far>) {
    let far = (computer.to_string(), project.to_string());
    let free = kept_free();
    let mut all = opened();
    let mut notes = Vec::new();
    // Two projects can use the same number. Then a page of one would call the API of the other.
    let clash = |o: &Opened| ways.iter().any(|w| w.inside == o.port);
    // One that only borrowed the number gives it back to the one that has it at home.
    let borrowed = |o: &Opened| ways.iter().any(|w| w.inside == o.port && w.outside == o.port) && o.way.outside != o.port;
    let closed: Vec<Far> = all.keys().filter(|k| **k != far && all[*k].iter().any(|o| clash(o) && (!stays(k) || borrowed(o)))).cloned().collect();
    for other in &closed {
        notes.push(format!("{} was closed here: it uses the same ports as {project}.", other.1));
        end(all.remove(other));
    }
    // One that had to move tries its own number again.
    let (mut old, gone): (Vec<_>, Vec<_>) = all.remove(&far).unwrap_or_default().into_iter().partition(|o| ways.iter().any(|w| w.inside == o.port));
    end(Some(gone));
    let mut new = Vec::new();
    for way in ways {
        let kept = old.iter().position(|o| o.port == way.inside).map(|i| Opened { way: way.clone(), ..old.remove(i) });
        let by = match all.iter().find(|(_, o)| o.iter().any(|o| o.port == way.inside)) {
            Some((other, _)) => Some(other.1.clone()),
            None => free.contains(&way.inside).then(|| "your own project".into()),
        };
        let made = kept.map_or_else(|| answer_at(&far, way, by), Ok);
        match made {
            Ok(o) => {
                notes.extend(o.note());
                new.push(o);
            }
            Err(error) => notes.push(format!("{} couldn't be opened here: {error:#}", way.name())),
        }
    }
    all.insert(far, new);
    (notes, closed)
}

impl Way {
    fn name(&self) -> &str {
        self.app.as_deref().unwrap_or("a part of it")
    }
}

impl Opened {
    /// Only when it isn't at its own number.
    fn note(&self) -> Option<String> {
        let by = self.by.as_deref().unwrap_or("another program");
        (self.port != self.way.inside).then(|| format!("Port {} is used by {by} on this device, so {} is at localhost:{} for now. It moves back by itself when the port is free.", self.way.inside, self.way.name(), self.port))
    }
}

/// Ports that a project of this device is about to use.
fn kept_free() -> Vec<u16> {
    Store::open().map(|s| s.state.kept_free.iter().filter(|(_, until)| **until > now()).map(|(port, _)| *port).collect()).unwrap_or_default()
}

/// A project of this computer is about to start: ports that were lent to a paired computer's apps come back to it.
pub fn make_room(store: &mut Store, ports: &[u16]) -> Result<()> {
    let uses = |ways: &[Way]| ways.iter().any(|w| ports.contains(&w.inside));
    if !wanted(&store.state).iter().any(|(_, ways)| uses(ways)) {
        return Ok(());
    }
    store.change(|s, _| {
        s.kept_free.retain(|_, until| *until > now());
        // Long enough to bring the project up. After that the number is taken anyway.
        s.kept_free.extend(ports.iter().map(|p| (*p, now() + 240)));
        Ok(())
    })?;
    tidy(store);
    // Another Forge process may hold them. It looks every two seconds.
    let end = Instant::now() + Duration::from_secs(5);
    while Instant::now() < end && ports.iter().any(|p| TcpStream::connect_timeout(&SocketAddr::new(LOCAL[0], *p), Duration::from_millis(200)).is_ok()) {
        std::thread::sleep(Duration::from_millis(250));
    }
    Ok(())
}

// ---- the same ports here, by themselves ----

/// Set in the one Forge process that keeps apps of other computers open here.
static FOLLOWS: AtomicBool = AtomicBool::new(false);

/// Keeps this device in step with its computers: what runs there is open here, each app under its own number.
pub fn follow() {
    static WATCHED: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());
    let watched = || WATCHED.lock().unwrap_or_else(|e| e.into_inner());
    FOLLOWS.store(true, Ordering::SeqCst);
    std::thread::spawn(move || loop {
        if let Ok(store) = Store::open() {
            for key in store.state.computers.iter().filter(|(_, c)| c.sync).map(|(key, _)| key) {
                if watched().insert(key.clone()) {
                    let key = key.clone();
                    std::thread::spawn(move || {
                        watch_computer(&key);
                        watched().remove(&key);
                    });
                }
            }
            tidy(&store);
        }
        std::thread::sleep(Duration::from_secs(2));
    });
}

/// Makes what is open here match what should be: another Forge process may have changed it, or a port became free.
fn tidy(store: &Store) {
    if !FOLLOWS.load(Ordering::SeqCst) {
        return;
    }
    let wanted = wanted(&store.state);
    let free = kept_free();
    let gone: Vec<Far> = opened().keys().filter(|far| !wanted.iter().any(|(w, _)| w == *far)).cloned().collect();
    for far in gone {
        end(opened().remove(&far));
    }
    for (far, ways) in wanted {
        let late = {
            let all = opened();
            match all.get(&far) {
                None => true,
                Some(o) => {
                    let own = |port: u16| all.values().flatten().any(|o| o.port == port);
                    o.iter().any(|o| free.contains(&o.port)) || o.iter().any(|o| o.port != o.way.inside && !free.contains(&o.way.inside) && !own(o.way.inside) && listeners(o.way.inside).is_ok())
                }
            }
        };
        if late {
            // The number it has now has to be given up as well.
            if opened().get(&far).is_some_and(|o| o.iter().any(|o| free.contains(&o.port))) {
                end(opened().remove(&far));
            }
            lead(&far.0, &far.1, &ways, |_| true);
        }
    }
}

/// Asks once and gets an answer whenever something starts or stops there. Ends when the user switches it off.
fn watch_computer(key: &str) {
    let on = || Store::open().ok().filter(|s| s.state.computers.get(key).is_some_and(|c| c.sync));
    let mut pause = 2;
    while let Some(mut store) = on() {
        let heard = (|| -> Result<()> {
            let mut channel = dial(&mut store, key)?;
            channel.wait_at_most(Some(Duration::from_secs(90)))?;
            let mut since = Value::Null;
            loop {
                channel.say(&json!({"op": "running", "args": {"since": since}}))?;
                let mut said = answer(&mut channel)?;
                since = said["since"].take();
                pause = 2;
                let Some(mut store) = on() else { return Ok(()) };
                in_step(&mut store, key, serde_json::from_value(said["projects"].take())?)?;
            }
        })();
        if heard.is_err() {
            // Off, asleep or without a network. What is open here stays and says so.
            std::thread::sleep(Duration::from_secs(pause));
            pause = (pause * 2).min(20);
        }
    }
}

/// `running`: every project that runs on that computer now.
fn in_step(store: &mut Store, key: &str, running: BTreeMap<String, Vec<Way>>) -> Result<()> {
    let Some(c) = store.state.computers.get(key) else { return Ok(()) };
    let synced: BTreeMap<String, Vec<Way>> = running.iter().filter(|(p, ways)| !ways.is_empty() && !c.closed.contains(*p) && !c.open.contains_key(*p)).map(|(p, w)| (p.clone(), w.clone())).collect();
    // One the user opened stays when it stops there: its page then says that it isn't running.
    let open: BTreeMap<String, Vec<Way>> = c.open.iter().map(|(p, old)| (p.clone(), running.get(p).filter(|w| !w.is_empty()).unwrap_or(old).clone())).collect();
    if synced != c.synced || open != c.open {
        store.change(|s, _| {
            if let Some(c) = s.computers.get_mut(key) {
                (c.synced, c.open) = (synced.clone(), open.clone());
            }
            Ok(())
        })?;
        let new = |far: &Far, ways: &Vec<Way>| opened().get(far).is_none_or(|o| o.iter().map(|o| &o.way).ne(ways));
        for (far, ways) in wanted(&store.state) {
            if new(&far, &ways) {
                lead(&far.0, &far.1, &ways, |_| true);
            }
        }
    }
    tidy(store);
    Ok(())
}

/// Switches it for one computer.
pub fn sync(store: &mut Store, key: &str, on: bool) -> Result<()> {
    store.change(|s, _| {
        let c = s.computers.get_mut(key).context("that computer isn't paired")?;
        c.sync = on;
        if on {
            c.closed.clear();
        } else {
            c.synced.clear();
        }
        Ok(())
    })?;
    tidy(store);
    Ok(())
}

/// Every running project with its browser ports. With the `since` of the last answer it waits until something changed.
pub fn running(store: &Store, since: Option<&str>) -> Result<Value> {
    let end = Instant::now() + Duration::from_secs(40);
    while since.is_some_and(|s| s == crate::model::last_change(&store.dir)) && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(400));
    }
    let since = crate::model::last_change(&store.dir);
    let store = Store::open()?;
    let mut projects = BTreeMap::new();
    for d in store.dockers() {
        for pod in d.containers(None)?.into_iter().filter(|c| c.role == "pod" && c.running) {
            // One of another Forge, or one that is just being removed.
            if let Ok(ports) = api::ports_of(&store, &pod) {
                projects.insert(pod.project, ports);
            }
        }
    }
    Ok(json!({"since": since, "projects": projects}))
}

fn end(ways: Option<Vec<Opened>>) {
    for o in ways.into_iter().flatten() {
        o.closed.store(true, Ordering::SeqCst);
        // The listeners only look when somebody knocks.
        for local in LOCAL {
            TcpStream::connect_timeout(&SocketAddr::new(local, o.port), Duration::from_millis(500)).ok();
        }
    }
}

/// `localhost` is one or the other, depending on the program that asks.
const LOCAL: [IpAddr; 2] = [IpAddr::V4(Ipv4Addr::LOCALHOST), IpAddr::V6(Ipv6Addr::LOCALHOST)];

/// Listens at both kinds of localhost. A device without IPv6 has only the first.
fn listeners(port: u16) -> io::Result<Vec<TcpListener>> {
    let first = TcpListener::bind((LOCAL[0], port))?;
    match TcpListener::bind((LOCAL[1], first.local_addr()?.port())) {
        Ok(second) => Ok(vec![first, second]),
        Err(e) if e.kind() == io::ErrorKind::AddrInUse => Err(e),
        Err(_) => Ok(vec![first]),
    }
}

/// `by`: what has the app's own number, when that is known already.
fn answer_at(far: &Far, way: &Way, by: Option<String>) -> Result<Opened> {
    // A listener that was just closed needs a moment to let go of its number.
    let first = (0..3).filter(|_| by.is_none()).find_map(|i| {
        std::thread::sleep(Duration::from_millis(i * 100));
        listeners(way.inside).ok()
    });
    let by = by.or_else(|| first.is_none().then(|| net::who_has(way.inside))?);
    // Next best is the number it has at home now.
    let second = || if way.outside == way.inside { listeners(0) } else { listeners(way.outside).or_else(|_| listeners(0)) };
    let listeners = first.map_or_else(second, Ok)?;
    let port = listeners[0].local_addr()?.port();
    let closed = Arc::new(AtomicBool::new(false));
    for listener in listeners {
        let (far, inside, closed) = (far.clone(), way.inside, closed.clone());
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                if closed.load(Ordering::SeqCst) {
                    break;
                }
                let far = far.clone();
                std::thread::spawn(move || carry(&far, inside, stream));
            }
        });
    }
    Ok(Opened { way: way.clone(), port, by, closed })
}

fn carry(far: &Far, inside: u16, stream: TcpStream) {
    stream.set_nodelay(true).ok();
    match reach(far, inside) {
        Ok(channel) => drop(channel.join(stream)),
        Err(error) => drop(explain(stream, &far.1, &format!("{error:#}"))),
    }
}

/// A connection to the app on the other computer.
fn reach((computer, project): &Far, inside: u16) -> Result<Channel> {
    let store = &mut Store::open()?;
    let known = |all: &BTreeMap<Far, Vec<Opened>>| all.get(&(computer.clone(), project.clone())).and_then(|o| o.iter().find(|o| o.way.inside == inside)).map(|o| o.way.outside);
    let mut outside = known(&opened()).context("it was closed here")?;
    for again in [true, false] {
        let mut channel = dial(store, computer)?;
        channel.wait_at_most(Some(Duration::from_secs(30)))?;
        channel.say(&json!({"op": "forward", "args": {"project": project, "port": outside}}))?;
        match answer(&mut channel) {
            Ok(_) => return Ok(channel),
            Err(error) if !again => return Err(error),
            Err(_) => {}
        }
        // It was started again since, and may have other numbers now. When it isn't running, this says so.
        let ways = ways(store, computer, project)?;
        outside = ways.iter().find(|w| w.inside == inside).context("this app isn't running there now")?.outside;
        for o in opened().get_mut(&(computer.clone(), project.clone())).into_iter().flatten() {
            if let Some(way) = ways.iter().find(|w| w.inside == o.way.inside) {
                o.way = way.clone();
            }
        }
        keep_open(store, computer, project, Some(ways))?;
    }
    unreachable!("the second try returns")
}

/// Tells a browser why there is no page. The page looks again by itself.
fn explain(mut stream: TcpStream, project: &str, why: &str) -> Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(3)))?;
    let mut asked = Vec::new();
    let mut piece = [0; 4096];
    while asked.len() < 64 * 1024 && !asked.windows(4).any(|w| w == b"\r\n\r\n") {
        match stream.read(&mut piece)? {
            0 => break,
            n => asked.extend_from_slice(&piece[..n]),
        }
    }
    let asked = String::from_utf8_lossy(&asked).to_lowercase();
    if !asked.lines().next().is_some_and(|l| l.contains(" http/1.")) {
        return Ok(());
    }
    let (kind, body) = if asked.contains("text/html") {
        let safe = |t: &str| t.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
        ("text/html", include_str!("away.html").replace("<!--project-->", &safe(project)).replace("<!--why-->", &safe(why)))
    } else {
        ("text/plain", format!("Forge: {project} can't be reached. {why}\n"))
    };
    write!(stream, "HTTP/1.1 502 Bad Gateway\r\nContent-Type: {kind}; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n{body}", body.len())?;
    stream.shutdown(Shutdown::Write)?;
    // Closing with something unread would take the answer back.
    io::copy(&mut stream.take(16 * 1024 * 1024), &mut io::sink()).ok();
    Ok(())
}

/// The addresses on this device of a project's apps.
pub fn here(computer: &str, project: &str) -> Vec<(Option<String>, u16)> {
    opened().get(&(computer.to_string(), project.to_string())).into_iter().flatten().map(|o| (o.way.app.clone(), o.port)).collect()
}

/// What isn't as usual about them.
pub fn notes_here(computer: &str, project: &str) -> Vec<String> {
    opened().get(&(computer.to_string(), project.to_string())).into_iter().flatten().filter_map(Opened::note).collect()
}

pub fn close_here(store: &mut Store, computer: &str, project: &str) -> Result<()> {
    store.change(|s, _| {
        if let Some(c) = s.computers.get_mut(computer) {
            c.open.remove(project);
            c.synced.remove(project);
            c.closed.insert(project.into());
        }
        Ok(())
    })?;
    end(opened().remove(&(computer.to_string(), project.to_string())));
    Ok(())
}

/// Forgets a computer and closes what is open from it.
pub fn forget(store: &mut Store, computer: &str) -> Result<()> {
    let mut all = opened();
    for far in all.keys().filter(|(c, _)| c == computer).cloned().collect::<Vec<_>>() {
        end(all.remove(&far));
    }
    drop(all);
    store.change(|s, _| Ok(s.computers.remove(computer))).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_device_that_this_forge_let_in_is_paired() {
        let vault = || Vault::with_key(&"07".repeat(32)).unwrap();
        let state = json!({"devices": {"aa": {"name": "Phone", "added": 1}, "bb": {"name": "Laptop", "added": 1}}});
        let mut store = Store { dir: "nowhere".into(), state: serde_json::from_value(state).unwrap(), vault: vault() };
        assert!(!is_paired(&store, "aa") && !is_paired(&store, "cc"));
        // Those from before are sealed, and a seal belongs to one device.
        seal_devices(&mut store.state, &vault()).unwrap();
        assert!(is_paired(&store, "aa") && is_paired(&store, "bb"));
        let sealed = store.state.devices["aa"].sealed.clone();
        store.state.devices.get_mut("bb").unwrap().sealed = sealed;
        assert!(!is_paired(&store, "bb"));
        // Once the app was here, one that somebody wrote into the file by hand stays worth nothing.
        store.state.settings.app = "forge-app".into();
        store.state.devices.get_mut("bb").unwrap().sealed.clear();
        seal_devices(&mut store.state, &vault()).unwrap();
        assert!(!is_paired(&store, "bb") && is_paired(&store, "aa"));
    }

    #[test]
    fn a_waiting_code_is_sealed_and_ends_by_itself() {
        let vault = Vault::with_key(&"07".repeat(32)).unwrap();
        let (code, mut state) = ([5; 32], State::default());
        assert_eq!(waiting_code(&state, &vault, 0), None);
        let text = format!("1000 {}", hex(&code));
        state.offer = Some(vault.seal(&text, OFFER).unwrap());
        assert_eq!(waiting_code(&state, &vault, 999), Some(code));
        assert_eq!(waiting_code(&state, &vault, 1000), None);
        // Written by hand, or sealed for something else: worth nothing.
        for made_up in [text.clone(), vault.seal(&text, "paired device aa:").unwrap()] {
            state.offer = Some(made_up);
            assert_eq!(waiting_code(&state, &vault, 999), None);
        }
    }

    #[test]
    fn a_connection_ends_when_its_device_may_not_connect_any_more() {
        let state = json!({"settings": {"devices": true, "home": ["a0:b1"]}, "devices": {"aa": {"name": "Phone", "added": 1}}});
        let mut store = Store { dir: "nowhere".into(), state: serde_json::from_value(state).unwrap(), vault: Vault::with_key(&"07".repeat(32)).unwrap() };
        seal_devices(&mut store.state, &store.vault).unwrap();
        let listener = TcpListener::bind((LOCAL[0], 0)).unwrap();
        let guest = |device: Option<&str>, way: &str, ago: u64| Guest {
            stream: TcpStream::connect(listener.local_addr().unwrap()).unwrap(), way: way.into(),
            came: Instant::now().checked_sub(Duration::from_secs(ago)).unwrap(), device: device.map(String::from),
        };
        let (phone, at_home, stranger) = (guest(Some("aa"), "", 60), guest(Some("aa"), "a0:b1", 60), guest(Some("cc"), "", 0));
        assert!(phone.may_stay(Some(&store)) && at_home.may_stay(Some(&store)) && phone.may_stay(None) && !stranger.may_stay(Some(&store)));
        // One that never finishes its greeting goes, also when the store can't be read.
        assert!(guest(None, "", 1).may_stay(None) && !guest(None, "", 11).may_stay(None) && !guest(None, "", 11).may_stay(Some(&store)));
        store.state.settings.home.clear();
        assert!(phone.may_stay(Some(&store)) && !at_home.may_stay(Some(&store)));
        store.state.settings.devices = false;
        assert!(!phone.may_stay(Some(&store)));
        store.state.settings.devices = true;
        store.state.devices.clear();
        assert!(!phone.may_stay(Some(&store)));
    }
}
