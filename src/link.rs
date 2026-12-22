//! The connection between paired devices. Both sides prove who they are with their own key (Noise IK); a new device
//! also needs the one-time code from the computer's screen. Everything is encrypted from end to end, so it doesn't
//! matter who else is on the network.

use crate::model::{Computer, Device, Store};
use crate::vault::{hex, random, unhex};
use crate::{api, net};
use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use snow::{Builder, HandshakeState, StatelessTransportState};
use std::collections::BTreeMap;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const PAIR: u8 = 1;
const TALK: u8 = 2;
const PIECE: usize = 16 * 1024;
const LONGEST_REQUEST: u64 = 4 * 1024 * 1024;
const LONGEST_ANSWER: u64 = 32 * 1024 * 1024;
const MOST_CONNECTIONS: usize = 128;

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
        let (mut from, mut to) = (other.try_clone()?, other);
        let own = output.stream.try_clone()?;
        let back = std::thread::spawn(move || {
            io::copy(&mut from, &mut output).ok();
            output.stream.shutdown(Shutdown::Write).ok();
        });
        io::copy(&mut input, &mut to).ok();
        to.shutdown(Shutdown::Write).ok();
        back.join().ok();
        own.shutdown(Shutdown::Both).ok();
        Ok(())
    }
}

// ---- the computer that is controlled ----

struct Offer {
    code: [u8; 32],
    until: Instant,
}
static OFFER: Mutex<Option<Offer>> = Mutex::new(None);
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
    listen()?;
    let code = random::<32>()?;
    let text = format!("forge:{}/{}/{}/{}/{}", identity(store)?.public, hex(&code), port(), addresses.join(","), hex(net::own_name().as_bytes()));
    *OFFER.lock().unwrap_or_else(|e| e.into_inner()) = Some(Offer { code, until: Instant::now() + Duration::from_secs(600) });
    Ok(text)
}

/// Waits for paired devices in the background, as long as device access is on.
pub fn listen() -> Result<()> {
    let mut listening = LISTENING.lock().unwrap_or_else(|e| e.into_inner());
    if *listening {
        return Ok(());
    }
    let listener = TcpListener::bind(("0.0.0.0", port())).with_context(|| format!("port {} is in use, so devices can't connect", port()))?;
    *listening = true;
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            if !Store::open().is_ok_and(|s| s.state.settings.devices) {
                break;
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

fn welcome(mut stream: TcpStream) -> Result<()> {
    let mut store = Store::open()?;
    if !net::allowed(&store.state.settings, stream.peer_addr()?.ip(), stream.local_addr()?.ip()) {
        bail!("not from here");
    }
    stream.set_nodelay(true)?;
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    stream.set_write_timeout(Some(Duration::from_secs(60)))?;
    let mut kind = [0];
    stream.read_exact(&mut kind)?;
    let keys = identity(&mut store)?;
    let code = match kind[0] {
        TALK => None,
        PAIR => Some(OFFER.lock().unwrap_or_else(|e| e.into_inner()).as_ref().filter(|o| o.until > Instant::now()).context("no code is waiting")?.code),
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
    if code.is_none() && !store.state.devices.contains_key(&device) {
        bail!("not paired");
    }
    let n = noise.write_message(&[], &mut scratch)?;
    send(&mut stream, &scratch[..n])?;
    let mut channel = Channel::new(stream, noise)?;
    if let Some(code) = code {
        // Only now is it certain that the other side knows the code: this message opens only with it.
        let hello = channel.hear(LONGEST_REQUEST)?.context("nothing was said")?;
        let mut offer = OFFER.lock().unwrap_or_else(|e| e.into_inner());
        if offer.as_ref().is_none_or(|o| o.code != code) {
            bail!("the code was used already");
        }
        *offer = None;
        let name: String = hello["name"].as_str().unwrap_or("device").chars().filter(|c| !c.is_control()).take(40).collect();
        store.change(|s, _| Ok(s.devices.insert(device, Device { name, added: now(), seen: now() })))?;
        return channel.say(&json!({"ok": {"name": net::own_name(), "addresses": net::addresses()}}));
    }
    if store.state.devices.get(&device).is_some_and(|d| d.seen + 60 < now()) {
        store.change(|s, _| {
            if let Some(d) = s.devices.get_mut(&device) {
                d.seen = now();
            }
            Ok(())
        })?;
    }
    channel.wait_at_most(Some(Duration::from_secs(90)))?;
    while let Some(request) = channel.hear(LONGEST_REQUEST)? {
        // It may have been removed while it was connected.
        if !Store::open()?.state.devices.contains_key(&device) {
            bail!("not paired any more");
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
        channel.say(&match api::from_device(op, args) {
            Ok(answer) => json!({"ok": answer}),
            Err(error) => json!({"error": format!("{error:#}")}),
        })?;
    }
    Ok(())
}

/// Only to the browser ports of a project that is running, never to anything else on this computer.
fn forward(args: &Value) -> Result<TcpStream> {
    let store = Store::open()?;
    let port = args["port"].as_u64().context("port")?;
    let open = api::ports(&store, args["project"].as_str().context("project")?)?;
    let port = open.iter().find(|p| u64::from(p.outside) == port).context("that port isn't open")?.outside;
    let stream = TcpStream::connect_timeout(&SocketAddr::from(([127, 0, 0, 1], port)), Duration::from_secs(5))?;
    stream.set_nodelay(true)?;
    Ok(stream)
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
        _ => "it can't be reached. Is Forge open there, and are both on Tailscale or on the home Wi-Fi?",
    })
}

/// None: something answered, but it isn't that computer or doesn't want this device.
fn greet(kind: u8, address: &str, private: &[u8], theirs: &[u8], code: Option<&[u8; 32]>) -> Result<Option<Channel>> {
    let to = address.to_socket_addrs()?.find(SocketAddr::is_ipv4).context("no address")?;
    let mut stream = TcpStream::connect_timeout(&to, Duration::from_secs(5))?;
    stream.set_nodelay(true)?;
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
    store.change(|s, _| Ok(s.computers.insert(key.clone(), Computer { name, addresses })))?;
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
    store.change(|s, _| Ok(s.computers.insert(computer.into(), Computer { name: name.into(), addresses })))?;
    Ok(())
}

/// Opens a port here that leads to the same app on the other computer, under the app's own number, so pages that
/// call `localhost` work unchanged. Returns the port.
pub fn bring_here(computer: &str, project: &str, inside: u16, outside: u16) -> Result<u16> {
    static BROUGHT: Mutex<BTreeMap<(String, String, u16), (u16, Arc<Mutex<u16>>)>> = Mutex::new(BTreeMap::new());
    let mut brought = BROUGHT.lock().unwrap_or_else(|e| e.into_inner());
    let key = (computer.to_string(), project.to_string(), inside);
    if let Some((port, to)) = brought.get(&key) {
        *to.lock().unwrap_or_else(|e| e.into_inner()) = outside;
        return Ok(*port);
    }
    let listener = TcpListener::bind(("127.0.0.1", inside)).or_else(|_| TcpListener::bind(("127.0.0.1", 0)))?;
    let port = listener.local_addr()?.port();
    let to = Arc::new(Mutex::new(outside));
    brought.insert(key, (port, to.clone()));
    let (computer, project) = (computer.to_string(), project.to_string());
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let (computer, project, outside) = (computer.clone(), project.clone(), *to.lock().unwrap_or_else(|e| e.into_inner()));
            std::thread::spawn(move || -> Result<()> {
                stream.set_nodelay(true)?;
                let mut channel = dial(&mut Store::open()?, &computer)?;
                channel.say(&json!({"op": "forward", "args": {"project": project, "port": outside}}))?;
                answer(&mut channel)?;
                channel.join(stream)
            });
        }
    });
    Ok(port)
}
