//! The web server. It has two sides that share nothing but the port:
//!
//! - `localhost`, for this computer's own browser: the page with everything on it.
//! - The address on each network the person has approved, for phones: each needs its own key, and can
//!   send things and collect what is waiting. It can't see the inbox, Downloads or anything else.
//!
//! On any other network nothing is listening.

use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};
use std::io::{ErrorKind, Read, SeekFrom};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard, mpsc};
use std::task::{Context, Poll};
use std::time::Duration;

use axum::Router;
use axum::body::{Body, BodyDataStream, Bytes};
use axum::extract::{ConnectInfo, Path as UrlPath, Request, State};
use axum::http::{HeaderMap, StatusCode, Uri, header};
use axum::middleware::{Next, from_fn, from_fn_with_state};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use axum::serve::Listener;
use futures_util::StreamExt;
use futures_util::stream::unfold;
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, percent_decode_str, utf8_percent_encode};
use qrcodegen::{QrCode, QrCodeEcc};
use serde_json::{Value, json};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncSeekExt, AsyncWrite, AsyncWriteExt, ReadBuf};
use tokio::net::{TcpListener, TcpSocket, TcpStream};
use tokio::sync::{Notify, oneshot, watch};
use tokio::task::{JoinHandle, spawn_blocking};
use tokio::time::{Instant, sleep, timeout};

use crate::arrivals::{Arrivals, OnItsWay, QUIET};
use crate::awake::Awake;
use crate::encryption::Encryption;
use crate::firewall::Wall;
use crate::folder::{Folder, capital};
use crate::guests::is_encrypted;
use crate::inbox::{Inbox, Item, free_name, opens, safe_name};
use crate::incoming::Incoming;
use crate::journal::{log, pace};
use crate::networks::{Approved, Network};
use crate::outbox::{Outbox, Waiting};
use crate::phones::{Phones, name_of};
use crate::places::Places;
use crate::ports::{Ports, Taken};
use crate::room::{Kept, Room};
use crate::update::{Tell, Updates};
use crate::zip::{self, Zip};
use crate::{arrivals, autostart, firewall, guests, here, host, picture, ports};

pub const LARGEST: u64 = 5 << 30;
/// Never fill the disk completely.
const SPARE: u64 = 1 << 30;
/// Seconds in which running the Shortcut means "send the screenshot I just took".
const FRESH: i64 = 120;
/// How many of the newest the page shows at first.
const FEW: usize = 5;
/// Longer texts go to the phone as a file. Few apps there take one that long, and a page shows it slowly.
const LONGEST_TEXT: u64 = 1 << 20;
/// How long an upload may stand still.
const PATIENCE: Duration = Duration::from_secs(60);
/// Somebody has the page open if it asked in this time. Only then it is worth looking at the firewall now and then.
const WATCHED: Duration = Duration::from_secs(10);
/// How long a phone gets to come through before the page says that none did.
const UNTIL_ASKED_WHY: Duration = Duration::from_secs(60);
/// How long the rest of a refused upload is taken. Enough for some 15 GB over a usual Wi-Fi.
const UNTIL_CUT_OFF: Duration = Duration::from_secs(600);
/// The same for somebody who isn't linked. Enough for a photo or a short video.
const UNTIL_STRANGERS_ARE_CUT_OFF: Duration = Duration::from_secs(30);

/// What a phone reads when its address isn't good (any more).
const NOT_LINKED: &str = "This address doesn't work any more. Open Phone Drop on the laptop and scan its code to get a new one.";

const LAPTOP_PAGE: &str = include_str!("../web/laptop.html");
const PHONE_PAGE: &str = include_str!("../web/phone.html");
const ENCRYPT_PAGE: &str = include_str!("../web/encrypt.html");
const ICON: &[u8] = include_bytes!("../assets/icon_32.png");
/// Signed, or a phone won't add them. See shortcuts/make.py.
const SHORTCUT: &[u8] = include_bytes!("../shortcuts/Phone Drop.shortcut");
/// Its iCloud link: one tap less than the file above, which is used while this is empty.
const LINK: &str = include_str!("../shortcuts/link.txt");

const IN_ADDRESS: &AsciiSet = &NON_ALPHANUMERIC.remove(b'-').remove(b'.').remove(b'_');

pub struct Options {
    /// The usual one. See ports.rs for what happens if it is taken.
    pub port: u16,
    pub data: PathBuf,
    pub folder: PathBuf,
    pub use_clipboard: bool,
    /// For tests: a network that is always there.
    pub pretend: Option<Ipv4Addr>,
    /// The folders of the menus it can be in.
    pub menus: Vec<PathBuf>,
    /// The keys that send what was copied.
    pub keys: Option<&'static str>,
    /// Shows that there is a newer version. Without it, nothing looks for one by itself.
    pub tell: Option<Tell>,
    /// Says that phones can't get in, while nobody has the page open.
    pub warn: Option<Box<dyn Fn() + Send + Sync>>,
    /// Shows what arrived.
    pub tell_arrived: Option<arrivals::Tell>,
    /// What a newer version is started with.
    pub arguments: Vec<String>,
}

struct Now {
    phones: Phones,
    approved: Approved,
    /// The ones this computer is on.
    networks: Vec<Network>,
    /// What phones know.
    port: u16,
    /// Why phones can't get in on an approved network.
    shut: Option<Shut>,
    /// Where they can.
    open: Vec<Open>,
    /// Networks that were approved since the program started.
    fresh: HashSet<String>,
    /// Networks that a phone came through on since then.
    reached: HashSet<String>,
    /// Firewalls of other makers.
    firewalls: Vec<String>,
    /// When the page last asked for news.
    seen: Option<Instant>,
    /// When the firewall was last asked.
    looked: Option<Instant>,
    /// When the screenshot was taken that the phone was last told to send, or could choose to.
    offered: Option<String>,
    /// The same, once something was sent. It isn't offered again.
    handled: Option<String>,
}

/// Why phones can't get in although the network is approved.
#[derive(Clone, Debug, PartialEq)]
enum Shut {
    Firewall(Wall),
    Port(Taken),
    /// The network doesn't give out addresses of the kind that only work inside it.
    Address,
}

impl Shut {
    /// Whether the person can do something about it, on this computer and on this network.
    fn can_be_opened(&self) -> bool {
        match self {
            Self::Firewall(wall) => wall.can_be_opened(),
            Self::Port(_) => true,
            Self::Address => false,
        }
    }

    fn for_page(&self) -> Value {
        let (why, name) = match self {
            Self::Firewall(Wall::NoRule) => ("ask", None),
            Self::Firewall(Wall::AgainstUs) => ("against-us", None),
            Self::Firewall(Wall::Rule(name)) => ("rule", Some(name)),
            Self::Firewall(Wall::Everything) => ("everything", None),
            Self::Firewall(Wall::Company) => ("company", None),
            Self::Port(Taken::By(name)) => ("program", name.as_ref()),
            Self::Port(Taken::OtherPerson) => ("person", None),
            Self::Port(Taken::Windows) => ("windows", None),
            Self::Address => ("address", None),
        };
        json!({ "why": why, "name": name })
    }
}

struct Open {
    network: String,
    address: Ipv4Addr,
    since: Instant,
}

/// An address to listen on, and the network that it is for.
type Place = (Ipv4Addr, u16, String);

pub struct App {
    ports: Ports,
    /// The page's own port. Usually the same as the phones', but it can do without that one.
    page_port: u16,
    data: PathBuf,
    pretend: Option<Ipv4Addr>,
    places: Places,
    keys: Option<&'static str>,
    updates: Updates,
    warn: Option<Box<dyn Fn() + Send + Sync>>,
    warned: AtomicBool,
    awake: Awake,
    arguments: Vec<String>,
    pub inbox: Inbox,
    arrivals: Arrivals,
    outbox: Outbox,
    room: Room,
    encryption: Arc<Encryption>,
    now: Mutex<Now>,
    sites: tokio::sync::Mutex<HashMap<Place, Site>>,
    look_again: Notify,
    /// This computer got or lost an address since the last look.
    moved: AtomicBool,
    /// The thread that asks Windows about networks and the firewall.
    windows: mpsc::Sender<Job>,
}

type Job = Box<dyn FnOnce() + Send>;

impl Now {
    fn is_watched(&self) -> bool {
        self.seen.is_some_and(|at| at.elapsed() < WATCHED)
    }

    /// Whether it is time to say that no phone has come through on this network.
    fn is_quiet(&self, network: &str) -> bool {
        let expected = self.phones.list.is_empty() || self.fresh.contains(network);
        let long = self.open.iter().any(|open| open.network == network && open.since.elapsed() > UNTIL_ASKED_WHY);
        expected && long && !self.reached.contains(network)
    }
}

impl App {
    /// Err says why it can't start, for the person to read.
    pub async fn start(options: Options) -> Result<Arc<Self>, String> {
        let Options { port, data, folder, use_clipboard, pretend, menus, keys, tell, warn, tell_arrived, arguments } = options;
        let place = data.display().to_string();
        let unusable = |error: std::io::Error| format!("Phone Drop can't save its settings in {place}.\n\n{error}");
        std::fs::create_dir_all(data.join("tmp")).map_err(unusable)?;
        crate::journal::open(&data);
        for left in std::fs::read_dir(data.join("tmp")).map_err(unusable)?.flatten() {
            let _ = std::fs::remove_file(left.path()); // uploads that were cut off
        }
        let inbox = Inbox::open(&data, Folder::open(&data, folder), use_clipboard);
        let arrivals = Arrivals::open(data.join("no-messages.txt"), tell_arrived);
        let outbox = Outbox::open(&data).map_err(unusable)?;
        let encryption = Arc::new(Encryption::open(&data));

        let phones = Phones::open(&data.join("phones.json"));
        let ports = Ports::new(&data, port);
        let (port, own) = Self::take_port(&ports, &phones)?;
        let page_port = own.local_addr().map_err(unusable)?.port();
        ports.set_of_page(page_port).map_err(unusable)?;

        let places = Places::open(menus, &data.join("menus.txt"));
        let updates = Updates::open(&data, tell);

        let (windows, jobs) = mpsc::channel::<Job>();
        std::thread::spawn(move || {
            host::prepare_thread();
            jobs.into_iter().for_each(|job| job());
        });
        let now = Now {
            phones,
            approved: Approved::open(&data.join("networks.json")),
            networks: Vec::new(),
            port,
            shut: None,
            open: Vec::new(),
            fresh: HashSet::new(),
            reached: HashSet::new(),
            firewalls: Vec::new(),
            seen: None,
            looked: None,
            offered: None,
            handled: None,
        };
        let app = Arc::new(Self {
            ports,
            page_port,
            data,
            pretend,
            places,
            keys,
            updates,
            warn,
            warned: AtomicBool::new(false),
            awake: Awake::default(),
            arguments,
            inbox,
            arrivals,
            outbox,
            room: Room::default(),
            encryption,
            now: Mutex::new(now),
            sites: Default::default(),
            look_again: Notify::new(),
            moved: AtomicBool::new(true),
            windows,
        });
        let own = own.set_nonblocking(true).and_then(|()| TcpListener::from_std(own)).map_err(unusable)?;
        std::mem::forget(Site::start(own, app.clone().laptop_side(), None)); // it stays open until the program ends
        let page = if page_port == port { String::new() } else { format!(", with the page on {page_port}") };
        log(format!("started on port {port}{page}"));
        Ok(app)
    }

    /// The port for phones, and the page's own one, which is open already.
    fn take_port(ports: &Ports, phones: &Phones) -> Result<(u16, std::net::TcpListener), String> {
        let port = ports.for_phones();
        let error = match ports::for_page(port) {
            Ok(own) => return Ok((port, own)),
            Err(error) => error,
        };
        log(format!("port {port} is taken: {:?}, {error}", ports::why(port, &error)));
        let none = |error: &std::io::Error| format!("Phone Drop can't open its page, because no port is free.\n\n{error}");
        let other = ports.another().ok_or_else(|| none(&error))?;
        let own = ports::for_page(other).map_err(|error| none(&error))?;
        // Phones that are linked only know the old one. They may still get in there, or else the page says why not.
        if !phones.list.is_empty() {
            return Ok((port, own));
        }
        ports.set_for_phones(other).map_err(|error| none(&error))?;
        Ok((other, own))
    }

    fn now(&self) -> MutexGuard<'_, Now> {
        self.now.lock().unwrap()
    }

    pub fn open_folder(&self) -> Result<(), String> {
        self.inbox.folder.ready().map(|folder| host::open(&folder.to_string_lossy()))
    }

    async fn ask_windows<T: Send + 'static>(&self, job: impl FnOnce() -> T + Send + 'static) -> Option<T> {
        let (sender, answer) = oneshot::channel();
        let _ = self.windows.send(Box::new(move || drop(sender.send(job()))));
        answer.await.ok()
    }

    /// The list may be busy for a moment, while a picture from it goes to the clipboard.
    async fn find(self: &Arc<Self>, id: &str) -> Option<Item> {
        let (app, id) = (self.clone(), id.to_string());
        spawn_blocking(move || app.inbox.find(&id)).await.ok().flatten()
    }

    // ---------------------------------------------------------------------- networks

    pub async fn serve(self: Arc<Self>) {
        let me = self.clone();
        host::when_network_changes(move || {
            me.moved.store(true, Relaxed);
            me.look_again.notify_one();
        });
        let me = self.clone();
        tokio::spawn(async move { me.updates.watch().await });
        let mut busy_until = Instant::now();
        loop {
            let moved = self.moved.swap(false, Relaxed);
            if moved {
                busy_until = Instant::now() + Duration::from_secs(20);
            }
            // Not knowing where we are counts as not approved.
            let mut here = self.ask_windows(here::connected).await.and_then(Result::ok).unwrap_or_default();
            let name = "Test network".to_string();
            here.extend(self.pretend.map(|address| Network {
                id: "test".into(),
                name,
                address,
                kind: firewall::HOME,
                vpn: false,
            }));
            self.follow(here, moved).await;
            // Windows needs a moment to recognise a new network. After that, wait until it changes.
            let settling = Instant::now() < busy_until;
            if !settling {
                self.warn_once();
            }
            let hoping = {
                let now = self.now();
                now.shut.is_some() && now.is_watched()
            };
            let pause = Duration::from_secs(if settling || hoping { 2 } else { 60 });
            let _ = timeout(pause, self.look_again.notified()).await;
        }
    }

    /// Phones used to get in, and the person can't know that they don't any more.
    fn warn_once(&self) {
        let now = self.now();
        let unnoticed = now.shut.as_ref().is_some_and(Shut::can_be_opened) && !now.phones.list.is_empty() && !now.is_watched();
        if unnoticed
            && !self.warned.swap(true, Relaxed)
            && let Some(warn) = &self.warn
        {
            warn();
        }
    }

    /// Listens on approved networks only, and stops the moment this computer is on a different one.
    /// `moved`: what was opened before may not work any more, even at the same address.
    async fn follow(self: &Arc<Self>, here: Vec<Network>, moved: bool) {
        let mut sites = self.sites.lock().await;
        {
            let mut now = self.now();
            for network in here.iter().filter(|network| !now.networks.contains(network)) {
                let answer = if now.approved.has(network) { "approved" } else { "not approved, staying off" };
                log(format!("on \"{}\": {answer}", network.name));
            }
            now.networks = here;
        }
        if moved {
            let mut gone = Vec::new();
            for (place, site) in sites.iter() {
                if !site.answers().await {
                    gone.push(place.clone());
                }
            }
            for place in gone {
                log(format!("{} went away for a moment", place.0));
                sites.remove(&place).unwrap().close().await;
            }
        }
        let shut = self.open_up(&mut sites).await;
        // No phone knows the old port yet, so nobody notices. If Windows can't say who has it, it may be about to be free.
        if matches!(shut, Some(Shut::Port(ref by)) if *by != Taken::By(None)) && self.now().phones.list.is_empty() {
            match self.change_port() {
                Ok(()) => drop(self.open_up(&mut sites).await),
                Err(error) => log(format!("could not take another port: {error}")),
            }
        }
    }

    /// Opens what should be open, closes everything else, and finds out what is in the way.
    async fn open_up(self: &Arc<Self>, sites: &mut HashMap<Place, Site>) -> Option<Shut> {
        let (wanted, port, watched) = {
            let now = self.now();
            let approved = now.networks.iter().filter(|network| now.approved.has(network));
            (approved.cloned().collect::<Vec<_>>(), now.port, now.is_watched())
        };
        let place_of = |network: &Network| (network.address, port, network.id.clone());
        let places: HashSet<Place> = wanted.iter().map(place_of).collect();
        let dropped: Vec<_> = sites.keys().filter(|place| !places.contains(place)).cloned().collect();
        for place in dropped {
            if let Some(site) = sites.remove(&place) {
                site.close().await; // and with it every phone there
            }
        }
        // Reading the rules takes a moment, so not while everything is fine and nobody is looking.
        let mut walls = HashMap::new();
        if watched || places.iter().any(|place| !sites.contains_key(place)) {
            let kinds: HashSet<i32> =
                wanted.iter().filter(|network| !network.address.is_loopback()).map(|network| network.kind).collect();
            let look = move || {
                let walls = kinds.into_iter().filter_map(|kind| Some((kind, firewall::wall(port, kind).ok()??)));
                (walls.collect::<HashMap<_, _>>(), firewall::others())
            };
            if let Some((found, others)) = self.ask_windows(look).await {
                walls = found;
                let mut now = self.now();
                (now.firewalls, now.looked) = (others, Some(Instant::now()));
            }
        }
        let (mut open, mut closed) = (Vec::new(), Vec::new());
        for network in &wanted {
            let wall = walls.get(&network.kind).filter(|_| !network.address.is_loopback()).cloned().map(Shut::Firewall);
            let why = if !is_nearby(network.address.into()) {
                Some(Shut::Address)
            } else if let Entry::Vacant(place) = sites.entry(place_of(network)) {
                // Listening without a rule would make Windows show its own, more confusing question.
                let ready = TcpSocket::new_v4().and_then(|socket| socket.bind((network.address, port).into()).map(|()| socket));
                match ready.and_then(|socket| if wall.is_none() { socket.listen(1024).map(Some) } else { Ok(None) }) {
                    Ok(None) => wall,
                    Ok(Some(listener)) => {
                        place.insert(Site::start(listener, self.clone().phone_side(&network.id), Some(self.encryption.clone())));
                        None
                    }
                    Err(error) => match ports::why(port, &error) {
                        Some(taken) => Some(Shut::Port(taken)),
                        None => continue, // it has just got this address, or lost it
                    },
                }
            } else {
                wall
            };
            match why {
                Some(why) => closed.push((&network.id, why)),
                None => open.push(Open { network: network.id.clone(), address: network.address, since: Instant::now() }),
            }
        }
        // One way in is enough.
        let shut = closed.into_iter().find(|(id, _)| !open.iter().any(|open| open.network == **id)).map(|(_, why)| why);
        let mut now = self.now();
        for place in &mut open {
            if let Some(before) =
                now.open.iter().find(|before| (&before.network, before.address) == (&place.network, place.address))
            {
                place.since = before.since;
            }
        }
        if shut != now.shut {
            log(shut.as_ref().map_or("phones can get in again".into(), |why| format!("phones can't get in: {why:?}")));
        }
        (now.open, now.shut) = (open, shut.clone());
        shut
    }

    /// Phones that know the old port have to be linked again. They are taken off the list, because whatever
    /// has that port now can hear their keys.
    fn change_port(&self) -> Result<(), String> {
        let port = self.ports.another().ok_or("No other port is free.")?;
        let mut now = self.now();
        let before: Vec<String> = now.phones.list.iter().map(|phone| phone.id.clone()).collect();
        let changed = now.phones.forget_all().and_then(|()| self.ports.move_phones(port, self.page_port));
        changed.map_err(|error| error.to_string())?;
        before.iter().for_each(|phone| self.outbox.for_any_instead(phone));
        now.port = port;
        // No phone was there on this one yet, and it gets some time before the page says so.
        now.reached.clear();
        now.open.iter_mut().for_each(|open| open.since = Instant::now());
        log(format!("changed to port {port}"));
        Ok(())
    }

    /// After the person changed something about networks.
    async fn follow_now(self: &Arc<Self>) {
        let here = self.now().networks.clone();
        self.follow(here, false).await;
        self.look_again.notify_one();
    }

    /// Ends with this program quitting and the newer one taking its place.
    async fn update(&self) -> Result<(), String> {
        let done = async {
            let program = self.updates.get().await?;
            let on_the_disk = || std::fs::read_dir(self.data.join("tmp")).is_ok_and(|mut coming| coming.next().is_some());
            if self.arrivals.is_anything_coming() || on_the_disk() {
                return Err("Something is still coming in. Try again when it's there.".into());
            }
            let arguments = self.arguments.clone();
            self.outbox.keep().map_err(|error| error.to_string())?;
            let changed = spawn_blocking(move || host::change_to(&program, &arguments)).await;
            changed.map_err(|error| error.to_string())?.map_err(|error| format!("It can't be put in place: {error}"))
        };
        let done: Result<(), String> = done.await;
        if let Err(why) = &done {
            log(format!("could not update: {why}"));
            self.outbox.do_not_keep();
            self.updates.finished();
        }
        done
    }

    // ----------------------------------------------------------------------- uploads

    /// What the laptop's own page sends, for the phone, as a file of its own.
    async fn save_upload(&self, headers: &HeaderMap, body: Body) -> Result<Upload, String> {
        let id = host::random_id().map_err(|error| error.to_string())?;
        let upload = Upload(self.data.join("tmp").join(id));
        let failed = |error: std::io::Error| format!("the laptop can't save it: {error}");
        let mut file = tokio::fs::File::create_new(&upload.0).await.map_err(failed)?;
        let mut coming = Pouring::start(headers, body, &self.data, &self.room).await?;
        while let Some(part) = coming.next().await? {
            file.write_all(&part).await.map_err(failed)?;
        }
        file.flush().await.map_err(failed)?;
        if coming.size == 0 { Err("nothing was sent".into()) } else { Ok(upload) }
    }

    /// What a phone sends. Large files go straight to the folder where they stay.
    async fn take_in(self: &Arc<Self>, headers: &HeaderMap, body: Body, on_its_way: &OnItsWay<'_>) -> Result<Incoming, String> {
        let kind = headers.get(header::CONTENT_TYPE).and_then(|kind| kind.to_str().ok()).unwrap_or("");
        let mut coming = Pouring::start(headers, body, &self.inbox.folder.path(), &self.room).await?;
        let (mut incoming, since) = (Incoming::new(kind)?, Instant::now());
        while let Some(part) = coming.next().await? {
            on_its_way.more(part.len());
            incoming.take(&part)?;
            if incoming.is_heavy() {
                let app = self.clone();
                let write = move || {
                    let folder = &app.inbox.folder;
                    let done = folder.ready().and_then(|to| incoming.write_out(&to).map_err(|error| folder.failed(&to, &error)));
                    done.map(|()| incoming)
                };
                incoming = spawn_blocking(write).await.map_err(|error| error.to_string())??;
            }
        }
        incoming.end()?;
        pace("received", coming.size, since.elapsed());
        if coming.size == 0 { Err("nothing was sent".into()) } else { Ok(incoming) }
    }

    /// Shows a message once the phone is done, and then nothing runs any more.
    fn wait_for_end(self: Arc<Self>) {
        tokio::spawn(async move {
            let mut again = Some(QUIET);
            while let Some(pause) = again {
                sleep(pause).await;
                let app = self.clone();
                let finished = move || {
                    app.inbox.settle();
                    app.arrivals.finished()
                };
                again = spawn_blocking(finished).await.unwrap_or(None);
            }
        });
    }
}

const NO_ROOM: &str = "the laptop does not have enough free space";

/// Room for this much, next to what other uploads were promised, and never the last of it. If not, says so.
fn room_for(size: u64, free: u64, room: &Room) -> Result<Kept, String> {
    if size > LARGEST {
        return Err("it is larger than 5 GB".into());
    }
    // A few words don't fill a disk.
    let spare = if size < 1 << 20 { SPARE / 10 } else { SPARE };
    let kept = if free < spare { None } else { room.keep(size, free - spare) };
    kept.ok_or(NO_ROOM.into())
}

/// A drive on the network can take long to answer, and nobody else should have to wait for that.
async fn free_in(folder: &Path) -> u64 {
    let folder = folder.to_owned();
    spawn_blocking(move || host::free_space(&folder)).await.unwrap_or(0)
}

/// An upload, piece by piece.
struct Pouring {
    /// None once it ended.
    body: Option<BodyDataStream>,
    folder: PathBuf,
    room: Room,
    kept: Kept,
    announced: bool,
    size: u64,
    checked: u64,
}

fn announced_size(headers: &HeaderMap) -> Option<u64> {
    headers.get(header::CONTENT_LENGTH)?.to_str().ok()?.parse().ok()
}

impl Pouring {
    async fn start(headers: &HeaderMap, body: Body, folder: &Path, room: &Room) -> Result<Self, String> {
        let (size, body) = (announced_size(headers), body.into_data_stream());
        match room_for(size.unwrap_or(0), free_in(folder).await, room) {
            Ok(kept) => {
                let (folder, room) = (folder.into(), room.clone());
                Ok(Self { body: Some(body), folder, room, kept, announced: size.is_some(), size: 0, checked: 0 })
            }
            Err(why) => {
                take_rest(body, UNTIL_CUT_OFF);
                Err(why)
            }
        }
    }

    async fn next(&mut self) -> Result<Option<Bytes>, String> {
        let Some(body) = &mut self.body else { return Ok(None) };
        let Some(part) = timeout(PATIENCE, body.next()).await.map_err(|_| "the upload stopped")? else {
            self.body = None;
            return Ok(None);
        };
        let part = part.map_err(|_| "the upload was cut off")?;
        self.size += part.len() as u64;
        if !self.announced && self.size - self.checked > 64 << 20 {
            self.kept = room_for(self.size, free_in(&self.folder).await, &self.room)?;
            self.checked = self.size;
        }
        self.kept.used(part.len());
        Ok(Some(part))
    }
}

impl Drop for Pouring {
    fn drop(&mut self) {
        if let Some(body) = self.body.take() {
            take_rest(body, UNTIL_CUT_OFF);
        }
    }
}

/// Phones and browsers may only read our answer once they have sent everything. If they can't, they say that
/// the connection broke, and not why. So what is left of an upload that was refused is still taken, for nothing.
fn take_rest(mut body: BodyDataStream, longest: Duration) {
    let rest = async move { while let Ok(Some(Ok(_))) = timeout(PATIENCE, body.next()).await {} };
    tokio::spawn(timeout(longest, rest));
}

/// An upload in progress. Gone once it is dropped.
struct Upload(PathBuf);

impl Drop for Upload {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

type Shared = State<Arc<App>>;
type Answer = Result<Response, Response>;

fn refuse(status: StatusCode, text: impl Into<String>) -> Response {
    (status, [(header::CONNECTION, "close")], text.into()).into_response()
}

fn not_found() -> Response {
    refuse(StatusCode::NOT_FOUND, "Not found")
}

fn failed(error: impl ToString) -> Response {
    refuse(StatusCode::INTERNAL_SERVER_ERROR, error.to_string())
}

fn host_of(headers: &HeaderMap) -> &str {
    headers.get(header::HOST).and_then(|host| host.to_str().ok()).unwrap_or("")
}

/// So that a page from elsewhere can't frame ours, learn its address, or run anything in it.
async fn careful(request: Request, next: Next) -> Response {
    let mut answer = next.run(request).await;
    let rules = "default-src 'self' 'unsafe-inline'; img-src 'self' blob:; frame-ancestors 'none'";
    for (name, value) in [
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (header::REFERRER_POLICY, "no-referrer"),
        (header::X_FRAME_OPTIONS, "DENY"),
        (header::HeaderName::from_static("cross-origin-resource-policy"), "same-origin"),
        (header::CACHE_CONTROL, "no-store"),
        (header::CONTENT_SECURITY_POLICY, rules),
    ] {
        // Nothing else sets any of these, but for the page about encryption, which has rules of its own.
        answer.headers_mut().entry(name).or_insert(value.parse().unwrap());
    }
    answer
}

// ----------------------------------------------------------------- the phone's side

impl App {
    fn phone_side(self: Arc<Self>, network: &str) -> Router {
        Router::new()
            .route("/{key}/", get(phone_page))
            .route("/{key}/Phone%20Drop.shortcut", get(shortcut))
            .route("/{key}/send", post(from_phone))
            .route("/{key}/waiting", get(waiting))
            .route("/{key}/collect", get(collect))
            .route("/{key}/get", get(collect_files))
            .route("/{key}/waiting/{id}/{name}", get(collect_file))
            .route("/{key}/all/{name}", get(collect_all))
            .route("/{key}/box", get(phone_box))
            .route("/{key}/encrypt", get(encrypt_page).post(encrypt))
            .route("/{key}/Phone%20Drop.mobileconfig", get(profile))
            .route("/{key}/done/{id}", post(phone_done))
            .route_layer(from_fn_with_state(self.clone(), with_key))
            .route("/encrypted", get(is_trusted))
            .route("/", get(front_door))
            .fallback(elsewhere)
            .layer(from_fn_with_state((self.clone(), network.to_string()), arrival))
            .layer(from_fn(careful))
            .with_state(self)
    }
}

/// Something came through on this network. While it is large and on its way, the laptop stays awake.
async fn arrival(
    State((app, network)): State<(Arc<App>, String)>,
    ConnectInfo(Caller(from)): ConnectInfo<Caller>,
    request: Request,
    next: Next,
) -> Response {
    {
        let mut now = app.now();
        // This computer can always reach itself, so that says nothing.
        if !now.networks.iter().any(|network| from == network.address) && !now.reached.contains(&network) {
            now.reached.insert(network);
        }
    }
    let answer = next.run(request.map(|body| app.awake.during(body))).await;
    answer.map(|body| app.awake.during(body))
}

/// A Shortcut shows the answer to what it sent, so one with an old address says what to do.
async fn elsewhere(request: Request) -> Response {
    if request.method() == "POST" { refuse(StatusCode::NOT_FOUND, NOT_LINKED) } else { not_found() }
}

async fn front_door() -> String {
    format!("Phone Drop is on, on {}. To use it, scan the code on its page there.", host::name())
}

async fn with_key(State(app): Shared, ConnectInfo(Caller(from)): ConnectInfo<Caller>, request: Request, next: Next) -> Response {
    let mut parts = request.uri().path().splitn(3, '/').skip(1);
    let (key, wish) = (parts.next().unwrap_or("").to_string(), parts.next().unwrap_or(""));
    if app.now().phones.know(&key, is_encrypted(request.headers())) {
        return next.run(request).await;
    }
    // A new phone comes with the code instead: in the browser, or with a Shortcut that scanned it.
    if request.method() == "GET" && ["", "waiting"].contains(&wish) {
        let name = name_of(request.headers().get(header::USER_AGENT).and_then(|agent| agent.to_str().ok()).unwrap_or(""));
        let linked = app.now().phones.link(&key, from, name);
        match linked {
            Ok(Some(key)) => {
                log(format!("linked a phone: {name}"));
                if wish.is_empty() {
                    return Redirect::to(&format!("/{key}/")).into_response();
                }
                let answer = json!({ "laptop": host::name(), "address": phone_address(request.headers(), &key) });
                return ([(header::CONTENT_TYPE, "application/json")], answer.to_string()).into_response();
            }
            Ok(None) => {}
            Err(error) => return failed(error),
        }
    }
    // Running the Shortcut on its own asks this first, and then has the person scan the code.
    let why = if wish == "waiting" { json!({ "unlinked": "This phone isn't linked any more." }).to_string() } else { NOT_LINKED.into() };
    take_rest(request.into_body().into_data_stream(), UNTIL_STRANGERS_ARE_CUT_OFF);
    sleep(Duration::from_secs(1)).await;
    refuse(StatusCode::FORBIDDEN, why)
}

/// However the phone got here, it will find us the same way again.
fn phone_address(headers: &HeaderMap, key: &str) -> String {
    let kind = if is_encrypted(headers) { "https" } else { "http" };
    format!("{kind}://{}/{key}/", host_of(headers))
}

/// Runs the Shortcut and has it keep this address.
fn link_to(address: &str) -> String {
    let link = format!("phonedrop:{address}");
    format!("shortcuts://run-shortcut?name=Phone%20Drop&input=text&text={}", utf8_percent_encode(&link, NON_ALPHANUMERIC))
}

async fn phone_page(State(app): Shared, headers: HeaderMap, UrlPath(key): UrlPath<String>) -> Response {
    let address = phone_address(&headers, &key);
    let add = match LINK.trim() {
        icloud if icloud.starts_with("https://www.icloud.com/shortcuts/") => icloud,
        _ if SHORTCUT.is_empty() => "",
        _ => "Phone%20Drop.shortcut",
    };
    let page = PHONE_PAGE.replace("{{name}}", &escaped(&host::name())).replace("{{address}}", &escaped(&address));
    let page = page.replace("{{limit}}", &LARGEST.to_string());
    let page = page.replace("{{place}}", &escaped(&app.inbox.folder.place()));
    let page = page.replace("{{encrypted}}", if is_encrypted(&headers) { "yes" } else if app.encryption.is_on() { "not yet" } else { "" });
    Html(page.replace("{{link}}", &escaped(&link_to(&address))).replace("{{add}}", add)).into_response()
}

/// How to turn on encryption, first as always and then encrypted, which shows that it works.
async fn encrypt_page(State(app): Shared, headers: HeaderMap) -> Answer {
    let there = app.encryption.address(host_of(&headers)).ok_or_else(not_found)?;
    let page = ENCRYPT_PAGE.replace("{{name}}", &escaped(&host::name())).replace("{{there}}", &escaped(&there));
    let rules = format!("default-src 'self' 'unsafe-inline'; connect-src 'self' {there}; frame-ancestors 'none'");
    Ok(([(header::CONTENT_SECURITY_POLICY, rules)], Html(page)).into_response())
}

/// The phone's new address. It must never leave here unencrypted.
async fn encrypt(State(app): Shared, headers: HeaderMap, UrlPath(key): UrlPath<String>) -> Answer {
    let certificate = app.encryption.id().filter(|_| is_encrypted(&headers)).ok_or_else(not_found)?;
    let key = app.now().phones.encrypt(&key, certificate).map_err(failed)?.ok_or_else(not_found)?;
    let address = phone_address(&headers, &key);
    let answer = json!({ "address": address, "link": link_to(&address) });
    Ok(([(header::CONTENT_TYPE, "application/json")], answer.to_string()).into_response())
}

async fn profile(State(app): Shared) -> Answer {
    let profile = app.encryption.profile().ok_or_else(not_found)?;
    Ok(([(header::CONTENT_TYPE, "application/x-apple-aspen-config")], profile).into_response())
}

/// The page asks this from its other, unencrypted address. That there is an answer says it all.
async fn is_trusted() -> Response {
    ([(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")], "yes").into_response()
}

pub fn escaped(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

async fn shortcut() -> Answer {
    if SHORTCUT.is_empty() {
        return Err(not_found());
    }
    let headers = [
        (header::CONTENT_TYPE, "application/octet-stream"),
        (header::CONTENT_DISPOSITION, "attachment; filename=\"Phone Drop.shortcut\""),
    ];
    Ok((headers, SHORTCUT).into_response())
}

/// What the phone sends. The answer is what it shows.
async fn from_phone(State(app): Shared, UrlPath(key): UrlPath<String>, headers: HeaderMap, body: Body) -> Answer {
    let refused = |why: String| refuse(StatusCode::BAD_REQUEST, format!("Not sent: {why}."));
    let kept = {
        let on_its_way = app.arrivals.start(&key, announced_size(&headers));
        match app.take_in(&headers, body, &on_its_way).await {
            Ok(incoming) => {
                let app = app.clone();
                let keep = move || app.inbox.receive(incoming);
                spawn_blocking(keep).await.unwrap_or_else(|_| Err("something went wrong on the laptop".into()))
            }
            Err(why) => {
                if why == NO_ROOM {
                    app.inbox.folder.has_trouble(&why);
                }
                Err(why)
            }
        }
    };
    // Only the phone needs to know about an upload that broke off, but a full disk is for both.
    let for_both = kept.as_ref().err().is_none_or(|why| app.inbox.folder.trouble() == Some(capital(why)));
    if for_both && app.arrivals.arrived(&key, kept.as_ref().map_err(|why| why.as_str())) {
        app.clone().wait_for_end();
    }
    let kept = kept.map_err(refused)?;
    {
        let mut now = app.now();
        now.handled = now.offered.take().or(now.handled.take());
    }
    let answer = match (kept.item.name, kept.copied) {
        (Some(name), _) => format!("{name} is in {}.", kept.place),
        (None, true) => "The text is ready to paste.".into(),
        (None, false) => "The text is on the laptop, but another program there is using the clipboard. Copy it from Phone Drop's page.".into(),
    };
    Ok(answer.into_response())
}

/// Marks things as collected once the phone has all of it.
struct Receipt {
    app: Arc<App>,
    /// The phone's id.
    phone: String,
    ids: Vec<String>,
    /// Bytes still to go.
    left: u64,
    /// Where the phone wanted to begin, and which bytes it got so far. Only for a single file.
    part: Option<std::ops::Range<u64>>,
    /// Keeps what it is about from being too old until then.
    _in_use: Vec<Arc<()>>,
    since: Instant,
}

impl Drop for Receipt {
    fn drop(&mut self) {
        match &self.part {
            Some(part) => {
                pace("sent", part.end - part.start, self.since.elapsed());
                self.ids.iter().for_each(|id| self.app.outbox.had(id, part.clone(), &self.phone));
            }
            None if self.left == 0 => self.app.outbox.collected(&self.ids, &self.phone),
            None => {}
        }
    }
}

impl App {
    /// The id of the phone with this key.
    fn phone(&self, key: &str) -> String {
        self.now().phones.whose(key).map(|phone| phone.id.clone()).unwrap_or_default()
    }

    /// Who gets what is sent now, as id and name. None for whichever phone comes first.
    fn for_whom(&self) -> Option<(String, String)> {
        self.now().phones.chosen().map(|phone| (phone.id.clone(), phone.name.clone()))
    }

    /// The same once it is here. That phone may be off the list by now, and then it is for any.
    fn if_still_linked(&self, whom: Option<(String, String)>) -> (Option<String>, Option<String>) {
        whom.filter(|(id, _)| self.now().phones.list.iter().any(|phone| phone.id == *id)).unzip()
    }
}

/// Seconds between two times from the phone, like 2026-12-26-18-40-05. Only their difference matters,
/// so its clock, calendar and time zone don't.
fn seconds_between(from: &str, to: &str) -> Option<i64> {
    let seconds = |time: &str| {
        let parts = time.split(|letter: char| !letter.is_ascii_digit()).filter(|part| !part.is_empty());
        let parts: Vec<i64> = parts.map(|part| part.parse().ok()).collect::<Option<_>>()?;
        let [year, month, day, hour, minute, second] = parts[..] else { return None };
        if !(1..=9999).contains(&year) || !(1..=12).contains(&month) {
            return None;
        }
        // Years that start in March have the leap day at their end.
        let (year, month) = if month > 2 { (year, month - 3) } else { (year - 1, month + 9) };
        let days = 365 * year + year / 4 - year / 100 + year / 400 + (153 * month + 2) / 5 + day;
        Some(((days * 24 + hour) * 60 + minute) * 60 + second)
    };
    Some(seconds(to)? - seconds(from)?)
}

/// The Shortcut asks this when it is run on its own, and does what it says under "pick". If there are
/// "choices", the person picks one. It looks that up in "gets" and "shots", because it can't compare texts:
/// a phone can lose the text to compare with when it adds a Shortcut.
async fn waiting(State(app): Shared, UrlPath(key): UrlPath<String>, headers: HeaderMap, uri: Uri) -> Response {
    let given = |name: &str| {
        let mut parts = uri.query().unwrap_or("").split('&');
        let found = parts.find_map(|part| part.strip_prefix(name)?.strip_prefix('=')).unwrap_or("");
        percent_decode_str(found).decode_utf8_lossy().into_owned()
    };
    let taken = given("screenshot");
    let is_new = seconds_between(&taken, &given("now")).is_some_and(|age| (0..=FRESH).contains(&age));
    let is_new = {
        let mut now = app.now();
        let is_new = is_new && now.handled.as_ref() != Some(&taken);
        now.offered = is_new.then_some(taken);
        is_new
    };
    let (get, screenshot, copied) = ("Get it", "Send the screenshot", "Send what I copied");
    let address = phone_address(&headers, &key);
    let mut answer = json!({
        "laptop": host::name(), "address": address, "pick": if is_new { screenshot } else { copied },
        "gets": { get: "yes" }, "shots": { screenshot: "yes" },
    });
    if let Some(question) = app.outbox.question(&app.phone(&key)) {
        answer["question"] = question.into();
        answer["choices"] = if is_new { json!([get, screenshot, copied]) } else { json!([get, copied]) };
    }
    ([(header::CONTENT_TYPE, "application/json")], answer.to_string()).into_response()
}

/// Everything that is waiting: text as it is, and for the rest where to get it.
async fn collect(State(app): Shared, UrlPath(key): UrlPath<String>, headers: HeaderMap) -> Response {
    list_for(app, &key, phone_address(&headers, &key), true)
}

/// The same with photos among the files, for a short Shortcut that people make themselves.
async fn collect_files(State(app): Shared, UrlPath(key): UrlPath<String>, headers: HeaderMap) -> Response {
    list_for(app, &key, phone_address(&headers, &key), false)
}

fn list_for(app: Arc<App>, key: &str, address: String, photos_apart: bool) -> Response {
    let phone = app.phone(key);
    let place = |item: &Waiting| format!("{address}waiting/{}/{}", item.id, utf8_percent_encode(&item.name, IN_ADDRESS));
    let (answer, texts) = app.outbox.list(&phone, place, photos_apart);
    let text = answer.to_string();
    let receipt = Receipt { app, phone, ids: texts, left: text.len() as u64, part: None, _in_use: Vec::new(), since: Instant::now() };
    let whole = unfold((Some(text), receipt), |(text, mut receipt)| async move {
        let text = text?;
        receipt.left = 0;
        Some((Ok::<_, std::io::Error>(Bytes::from(text)), (None, receipt)))
    });
    ([(header::CONTENT_TYPE, "application/json")], Body::from_stream(whole)).into_response()
}

/// What the page on the phone lists. It does everything the Shortcut does, in any phone's browser.
async fn phone_box(State(app): Shared, UrlPath(key): UrlPath<String>) -> Response {
    let rows = app.outbox.waiting_for(&app.phone(&key)).into_iter().map(|item| {
        let picture = item.path.is_some() && kind_of(&item.name).starts_with("image/");
        json!({ "id": item.id, "kind": item.kind, "name": item.name, "size": item.size, "picture": picture })
    });
    let answer = serde_json::Value::from_iter(rows).to_string();
    ([(header::CONTENT_TYPE, "application/json")], answer).into_response()
}

/// Copied or saved by hand, which only the person knows.
async fn phone_done(State(app): Shared, UrlPath((key, id)): UrlPath<(String, String)>) -> &'static str {
    app.outbox.collected(&[id], &app.phone(&key));
    "ok"
}

/// Where to begin and end, if a browser goes on with a download or fetches a file in parts.
fn part_of(headers: &HeaderMap, size: u64) -> Option<std::ops::Range<u64>> {
    let (from, to) = headers.get(header::RANGE)?.to_str().ok()?.strip_prefix("bytes=")?.split_once('-')?;
    let part = match (from.parse(), to.parse::<u64>()) {
        (Ok(from), Ok(last)) => from..size.min(last.saturating_add(1)),
        (Ok(from), Err(_)) if to.is_empty() => from..size,
        (Err(_), Ok(last)) if from.is_empty() => size.saturating_sub(last)..size,
        _ => return None,
    };
    (part.start < part.end).then_some(part)
}

fn download(name: &str, size: u64, body: Body) -> Response {
    let headers = [
        (header::CONTENT_TYPE, kind_of(name).to_string()),
        (header::CONTENT_LENGTH, size.to_string()),
        (header::CONTENT_DISPOSITION, format!("attachment; filename*=UTF-8''{}", utf8_percent_encode(name, IN_ADDRESS))),
    ];
    (headers, body).into_response()
}

/// With "?look" it is only shown on the page, and still waits.
async fn collect_file(
    State(app): Shared,
    UrlPath((key, id, _)): UrlPath<(String, String, String)>,
    uri: Uri,
    headers: HeaderMap,
) -> Answer {
    let phone = app.phone(&key);
    let item = app.outbox.find(&id, &phone).ok_or_else(not_found)?;
    let path = item.path.ok_or_else(not_found)?;
    let mut file = tokio::fs::File::open(path).await.map_err(|_| not_found())?;
    let asked = part_of(&headers, item.size);
    let part = asked.clone().unwrap_or(0..item.size);
    file.seek(SeekFrom::Start(part.start)).await.map_err(failed)?;
    let size = part.end - part.start;
    let ids = if uri.query() == Some("look") { Vec::new() } else { vec![id.clone()] };
    let receipt = Receipt { app, phone, ids, left: size, part: Some(part.start..part.start), _in_use: vec![item.in_use], since: Instant::now() };
    let parts = unfold((file, receipt), |(mut file, mut receipt)| async move {
        if receipt.left == 0 {
            return None;
        }
        let mut part = vec![0; receipt.left.min(256 << 10) as usize];
        let done = file.read_exact(&mut part).await;
        if done.is_ok() {
            receipt.left -= part.len() as u64;
            if let Some(so_far) = &mut receipt.part {
                so_far.end += part.len() as u64;
            }
        }
        Some((done.map(|_| Bytes::from(part)), (file, receipt)))
    });
    let mut answer = download(&item.name, size, Body::from_stream(parts));
    // With these, a browser goes on where a download was interrupted. What an id stands for never changes.
    answer.headers_mut().insert(header::ACCEPT_RANGES, "bytes".parse().unwrap());
    answer.headers_mut().insert(header::ETAG, format!("\"{id}\"").parse().map_err(failed)?);
    if asked.is_some() {
        *answer.status_mut() = StatusCode::PARTIAL_CONTENT;
        let place = format!("bytes {}-{}/{}", part.start, part.end - 1, item.size);
        answer.headers_mut().insert(header::CONTENT_RANGE, place.parse().map_err(failed)?);
    }
    Ok(answer)
}

/// All photos and files as one ZIP, made while it is sent. They count as collected once all of it is there.
async fn collect_all(State(app): Shared, UrlPath((key, name)): UrlPath<(String, String)>) -> Answer {
    let phone = app.phone(&key);
    let (mut entries, mut ids, mut in_use) = (Vec::<zip::Entry>::new(), Vec::new(), Vec::new());
    for item in app.outbox.waiting_for(&phone).into_iter().rev().filter(|item| item.path.is_some()) {
        let taken = |name: &str| entries.iter().any(|entry| entry.name.eq_ignore_ascii_case(name));
        let name = free_name(&item.name, taken);
        entries.push(zip::Entry { name, path: item.path, size: item.size, sum: None, changed: host::local_time_of(item.at) });
        ids.push(item.id);
        in_use.push(item.in_use);
    }
    if entries.is_empty() {
        return Err(refuse(StatusCode::NOT_FOUND, "Nothing is waiting on the laptop."));
    }
    let zip = Zip::new(entries);
    let size = zip.size();
    let receipt = Receipt { app, phone, ids, left: size, part: None, _in_use: in_use, since: Instant::now() };
    let parts = unfold((Some(zip), receipt), |(zip, mut receipt)| async move {
        let mut zip = zip.filter(|_| receipt.left > 0)?;
        let read = spawn_blocking(move || {
            let mut part = Vec::new();
            zip.by_ref().take(256 << 10).read_to_end(&mut part).map(|_| (zip, part))
        });
        Some(match read.await.unwrap_or_else(|error| Err(std::io::Error::other(error))) {
            Ok((zip, part)) => {
                receipt.left -= part.len() as u64;
                (Ok(Bytes::from(part)), (Some(zip), receipt))
            }
            Err(error) => (Err(error), (None, receipt)),
        })
    });
    Ok(download(&name, size, Body::from_stream(parts)))
}

/// The phone goes by this as much as by the name.
fn kind_of(name: &str) -> &'static str {
    let path = Path::new(name);
    let ending = path.extension().and_then(|ending| ending.to_str()).unwrap_or("").to_ascii_lowercase();
    picture::shown_as(path).unwrap_or(match ending.as_str() {
        "heic" | "heif" => "image/heic",
        "tif" | "tiff" => "image/tiff",
        "mov" => "video/quicktime",
        "mp4" | "m4v" => "video/mp4",
        "mp3" => "audio/mpeg",
        "m4a" => "audio/mp4",
        "pdf" => "application/pdf",
        "zip" => "application/zip",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "pptx" => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        _ => "application/octet-stream",
    })
}

// ---------------------------------------------------------------- the laptop's side

impl App {
    fn laptop_side(self: Arc<Self>) -> Router {
        Router::new()
            .route("/", get(async || Html(LAPTOP_PAGE)))
            .route("/icon.png", get(async || ([(header::CONTENT_TYPE, "image/png")], ICON)))
            .route("/api/state", get(state))
            .route("/code.svg", get(code))
            .route("/file/{id}", get(picture_file))
            .route("/api/send/text", post(send_text))
            .route("/api/send/file/{name}", post(send_file))
            .route("/api/rename/{id}", post(rename))
            .route("/api/{action}", post(act))
            .route("/api/{action}/{id}", post(act_on))
            .fallback(async || not_found())
            .layer(from_fn_with_state(self.clone(), from_own_page))
            .layer(from_fn(careful))
            .with_state(self)
    }
}

/// Any website can point a name of its own at this computer, or post to it. The first shows in Host,
/// and the second can't add a header of its own.
async fn from_own_page(State(app): Shared, request: Request, next: Next) -> Response {
    let host = host_of(request.headers());
    let named = ["localhost", "127.0.0.1"].iter().any(|name| host == format!("{name}:{}", app.page_port));
    let ours = request.method() == "GET" || request.headers().get("x-phone-drop").is_some_and(|value| value == "1");
    if !named || !ours {
        return refuse(StatusCode::FORBIDDEN, "Not allowed");
    }
    next.run(request).await
}

/// With "?few" it only has the newest of what arrived, for a page that shows no more.
async fn state(State(app): Shared, uri: Uri) -> Response {
    let (asked, most) = (app.clone(), if uri.query() == Some("few") { FEW } else { usize::MAX });
    let (items, count) = spawn_blocking(move || asked.inbox.rows(most)).await.unwrap_or_default();
    let (networks, shut, port, firewalls, phones, code) = {
        let mut now = app.now();
        now.seen = Some(Instant::now());
        if now.looked.is_none_or(|at| at.elapsed() > WATCHED) {
            app.look_again.notify_one();
        }
        let code = now.phones.number();
        let mut seen = HashSet::new();
        let here = now.networks.iter().filter(|network| seen.insert(network.id.clone()));
        let mut rows: Vec<_> = here
            .map(|network| {
                let open = now.open.iter().find(|open| open.network == network.id);
                json!({
                    "id": network.id, "name": network.name, "here": true, "approved": now.approved.has(network), "vpn": network.vpn,
                    "address": open.map(|open| open.address), "quiet": now.is_quiet(&network.id),
                })
            })
            .collect();
        let away = now.approved.names.iter().filter(|(id, _)| !seen.contains(*id));
        rows.extend(away.map(|(id, name)| json!({ "id": id, "name": name, "here": false, "approved": true })));
        let phones = now.phones.list.iter();
        let (chosen, current) = (now.phones.chosen().map(|phone| &phone.id), app.encryption.id());
        let phones = phones.map(|phone| {
            let encrypted = phone.certificate.is_some();
            json!({
                "id": phone.id, "name": phone.name, "linked": phone.linked, "used": phone.used, "chosen": chosen == Some(&phone.id),
                "encrypted": encrypted, "lost": encrypted && phone.certificate != current,
            })
        });
        let shut = now.shut.as_ref().map(Shut::for_page);
        (rows, shut, now.port, now.firewalls.clone(), Value::from_iter(phones), code)
    };
    let mut waiting = app.outbox.rows();
    // The page asks often, and shows only how a text begins.
    waiting.iter_mut().filter(|item| item.kind == "text").for_each(|item| item.name = item.name.chars().take(300).collect());
    let answer = json!({
        "name": host::name(),
        "networks": networks,
        "shut": shut,
        "port": port,
        "firewalls": firewalls,
        "named": host::as_address(&host::name()).is_some(),
        "phones": phones,
        "code": code,
        "startsByItself": autostart::is_on(),
        "inMenus": app.places.is_on(),
        "encryption": app.encryption.is_on(),
        "update": app.updates.for_page(),
        "keys": app.keys,
        "limit": LARGEST,
        "waiting": waiting,
        "items": items,
        "count": count,
        "coming": app.arrivals.for_page(),
        "folder": app.inbox.folder.for_page(),
        "messages": app.arrivals.is_on(),
    });
    ([(header::CONTENT_TYPE, "application/json")], answer.to_string()).into_response()
}

/// What a new phone scans. It lets one phone in, so only this computer's browser gets it. With
/// "?on=192.168.0.2" it has that address instead of the name.
async fn code(State(app): Shared, uri: Uri) -> Answer {
    let (code, port, open) = {
        let mut now = app.now();
        (now.phones.code().map_err(failed)?, now.port, now.open.iter().map(|open| open.address.to_string()).collect::<Vec<_>>())
    };
    let address = match uri.query().and_then(|query| query.split('&').find_map(|part| part.strip_prefix("on="))) {
        Some(number) => open.into_iter().find(|address| address == number),
        None => host::as_address(&host::name()).or(open.into_iter().next()),
    };
    let address = format!("http://{}:{port}/{code}/", address.ok_or_else(not_found)?);
    let code = QrCode::encode_text(&address, QrCodeEcc::Medium).map_err(|_| not_found())?;
    let mut dots = String::new();
    for y in 0..code.size() {
        for x in (0..code.size()).filter(|&x| code.get_module(x, y)) {
            dots += &format!("M{x} {y}h1v1h-1z");
        }
    }
    let size = code.size() + 8;
    let svg = format!(
        "<svg xmlns='http://www.w3.org/2000/svg' viewBox='-4 -4 {size} {size}' shape-rendering='crispEdges'>\
         <path fill='#fff' d='M-4-4h{size}v{size}h-{size}z'/><path d='{dots}'/></svg>"
    );
    Ok(([(header::CONTENT_TYPE, "image/svg+xml")], svg).into_response())
}

async fn picture_file(State(app): Shared, UrlPath(id): UrlPath<String>) -> Answer {
    let path = app.find(&id).await.and_then(|item| item.path).ok_or_else(not_found)?;
    let kind = picture::shown_as(&path).ok_or_else(not_found)?;
    let file = tokio::fs::File::open(path).await.map_err(|_| not_found())?;
    let size = file.metadata().await.map_err(failed)?.len();
    // In parts, because the name says that it is a picture, but it may be as large as a video.
    let parts = unfold((file, size), |(mut file, left)| async move {
        if left == 0 {
            return None;
        }
        let mut part = vec![0; left.min(256 << 10) as usize];
        let done = file.read_exact(&mut part).await;
        Some((done.map(|size| Bytes::from(part).slice(..size)), (file, left - left.min(256 << 10))))
    });
    Ok(([(header::CONTENT_TYPE, kind.to_string()), (header::CONTENT_LENGTH, size.to_string())], Body::from_stream(parts)).into_response())
}

/// Says who gets it, if that is only one of several phones.
fn added(to: Option<String>) -> Response {
    to.map_or("ok".into(), |name| format!("for {name}")).into_response()
}

async fn send_text(State(app): Shared, headers: HeaderMap, body: Body) -> Answer {
    let whom = app.for_whom();
    if headers.get(header::CONTENT_LENGTH).is_some_and(|size| size == "0") {
        return Err(refuse(StatusCode::BAD_REQUEST, "There is no text."));
    }
    let upload = app.save_upload(&headers, body).await;
    let upload = upload.map_err(|why| refuse(StatusCode::BAD_REQUEST, format!("The text was not added: {why}.")))?;
    let (to, name) = app.if_still_linked(whom);
    if upload.0.metadata().map_err(failed)?.len() > LONGEST_TEXT {
        app.outbox.add_file("Text.txt", &upload.0, to).map_err(failed)?;
        return Ok(added(name));
    }
    let text = std::fs::read(&upload.0).map_err(failed)?;
    let text = String::from_utf8_lossy(&text);
    if text.trim().is_empty() {
        return Err(refuse(StatusCode::BAD_REQUEST, "There is no text."));
    }
    app.outbox.add_text(&text, to).map_err(failed)?;
    Ok(added(name))
}

async fn send_file(State(app): Shared, UrlPath(name): UrlPath<String>, headers: HeaderMap, body: Body) -> Answer {
    let whom = app.for_whom();
    let upload = app.save_upload(&headers, body).await;
    let upload = upload.map_err(|why| refuse(StatusCode::BAD_REQUEST, format!("{name} was not added: {why}.")))?;
    let (to, for_name) = app.if_still_linked(whom);
    app.outbox.add_file(&safe_name(&name), &upload.0, to).map_err(failed)?;
    Ok(added(for_name))
}

async fn rename(State(app): Shared, UrlPath(id): UrlPath<String>, name: String) -> Answer {
    let renamed = app.now().phones.rename(&id, &name).map_err(failed)?;
    if renamed { Ok("ok".into_response()) } else { Err(refuse(StatusCode::BAD_REQUEST, "Give the phone a name.")) }
}

async fn act(State(app): Shared, UrlPath(action): UrlPath<String>) -> Answer {
    match action.as_str() {
        "folder" => app.open_folder().map_err(failed)?,
        "clear" => spawn_blocking(move || app.inbox.clear()).await.map_err(failed)?.map_err(failed)?,
        "usual-folder" => app.inbox.folder.choose(None).map_err(failed)?,
        "choose-folder" => {
            let now = app.inbox.folder.path();
            let Some(path) = spawn_blocking(move || host::pick_folder(&now)).await.map_err(failed)?.map_err(failed)? else {
                return Ok("ok".into_response());
            };
            spawn_blocking(move || app.inbox.folder.choose(Some(path))).await.map_err(failed)?.map_err(|why| refuse(StatusCode::CONFLICT, why))?;
        }
        "allow-phones" => {
            // Windows asks the person, so this may take a while.
            let port = app.now().port;
            let asked = spawn_blocking(move || {
                host::prepare_thread();
                firewall::ask(port)
            });
            if !asked.await.unwrap_or(false) {
                return Err(refuse(StatusCode::CONFLICT, "Windows didn't get permission. Try again and click Yes."));
            }
            log("allowed through Windows Firewall");
            app.follow_now().await;
            if app.now().shut.as_ref().is_some_and(|why| matches!(why, Shut::Firewall(wall) if wall.can_be_opened())) {
                let how = "Windows Firewall still keeps phones out. Open its settings, choose Allow an app through firewall, and tick Phone Drop.";
                return Err(refuse(StatusCode::CONFLICT, how));
            }
        }
        // Where the person finds the rules, or the switch that blocks everything.
        "firewall" => {
            let rules = matches!(app.now().shut, Some(Shut::Firewall(Wall::Rule(_))));
            host::open(if rules { "wf.msc" } else { "windowsdefender://network" });
        }
        "change-port" => {
            app.change_port().map_err(failed)?;
            app.follow_now().await;
        }
        "look-for-updates" => app.updates.look(true).await.map_err(|why| refuse(StatusCode::BAD_GATEWAY, why))?,
        "update" => {
            app.update().await.map_err(|why| refuse(StatusCode::CONFLICT, why))?;
            // The page gets its answer first.
            tokio::spawn(async {
                sleep(Duration::from_millis(500)).await;
                host::quit();
            });
        }
        _ => return Err(not_found()),
    }
    Ok("ok".into_response())
}

async fn act_on(State(app): Shared, UrlPath((action, id)): UrlPath<(String, String)>) -> Answer {
    match action.as_str() {
        "approve" => {
            let network = app.now().networks.iter().find(|network| network.id == id).cloned();
            let network = network.ok_or_else(|| refuse(StatusCode::CONFLICT, "The laptop is no longer on that network."))?;
            app.now().approved.add(&network).map_err(failed)?;
            app.now().fresh.insert(network.id.clone());
            log(format!("approved \"{}\"", network.name));
            app.follow_now().await;
        }
        "disapprove" => {
            app.now().approved.remove(&id).map_err(failed)?;
            log("took back the approval of a network");
            app.follow_now().await;
        }
        "unlink" => {
            app.now().phones.remove(&id).map_err(failed)?;
            app.outbox.for_any_instead(&id);
            log("took a phone off the list");
        }
        "start-by-itself" => autostart::set(id == "on").map_err(failed)?,
        "updates" => app.updates.set(id == "on").map_err(failed)?,
        "messages" => app.arrivals.set(id == "on").map_err(failed)?,
        "in-menus" => app.places.set(id == "on").map_err(failed)?,
        "encryption" => app.encryption.set(id == "on").map_err(|why| refuse(StatusCode::CONFLICT, why))?,
        "unsend" => app.outbox.remove(&id),
        "send-again" => app.outbox.send_again(&id, app.for_whom().unzip().0),
        "send-to" => app.now().phones.choose(&id).map_err(failed)?,
        "copy" | "show" | "open" | "remove" => {
            let item = app.find(&id).await.ok_or_else(not_found)?;
            match (action.as_str(), item.path.clone()) {
                ("remove", _) => spawn_blocking(move || app.inbox.remove(&id)).await.map_err(failed)?.map_err(failed)?,
                ("show", Some(path)) => {
                    app.ask_windows(move || host::show_in_folder(&[path])).await.unwrap_or(Ok(())).map_err(failed)?;
                }
                ("open", Some(path)) if opens(&item) => {
                    let open = move || path.is_file().then(|| host::open(&path.to_string_lossy()));
                    app.ask_windows(open).await.flatten().ok_or_else(not_found)?;
                }
                ("copy", _) => {
                    let copied = spawn_blocking(move || app.inbox.copy_again(&item)).await;
                    copied.map_err(failed)?.map_err(failed)?;
                }
                _ => return Err(not_found()),
            }
        }
        _ => return Err(not_found()),
    }
    Ok("ok".into_response())
}

// ------------------------------------------------------------------- listening

/// One address to reach us on. Closing it cuts off everyone who came in that way.
struct Site {
    task: JoinHandle<()>,
    address: Option<SocketAddr>,
    _open: watch::Sender<()>,
}

impl Site {
    fn start(listener: TcpListener, side: Router, encryption: Option<Arc<Encryption>>) -> Self {
        let (open, watching) = watch::channel(());
        let address = listener.local_addr();
        let task = tokio::spawn(async move {
            guests::serve(Door { listener, watching }, side, encryption).await;
        });
        Self { task, address: address.ok(), _open: open }
    }

    /// Whether this computer still gets in there. Being slow doesn't count as no.
    async fn answers(&self) -> bool {
        let Some(address) = self.address else { return false };
        !matches!(timeout(Duration::from_secs(4), TcpStream::connect(address)).await, Ok(Err(_)))
    }

    async fn close(self) {
        self.task.abort();
        let _ = self.task.await;
    }
}

/// Who is asking.
#[derive(Clone)]
pub struct Caller(pub IpAddr);

struct Door {
    listener: TcpListener,
    watching: watch::Receiver<()>,
}

/// Only home networks and hotspots use these, so nobody from the internet gets in.
fn is_nearby(address: IpAddr) -> bool {
    matches!(address, IpAddr::V4(v4) if v4.is_private() || v4.is_loopback() || v4.is_link_local())
}

impl Listener for Door {
    type Io = Line;
    type Addr = SocketAddr;

    async fn accept(&mut self) -> (Line, SocketAddr) {
        loop {
            match self.listener.accept().await {
                Ok((stream, from)) if is_nearby(from.ip()) => {
                    let _ = stream.set_nodelay(true);
                    let mut watching = self.watching.clone();
                    let cut = Box::pin(async move { while watching.changed().await.is_ok() {} });
                    return (Line { stream, cut: Some(cut) }, from);
                }
                Ok(_) => {}
                Err(_) => sleep(Duration::from_millis(500)).await,
            }
        }
    }

    fn local_addr(&self) -> std::io::Result<SocketAddr> {
        self.listener.local_addr()
    }
}

/// A connection that ends when its site closes.
pub struct Line {
    stream: TcpStream,
    /// Finishes when the site closes. None once it has.
    cut: Option<Pin<Box<dyn Future<Output = ()> + Send>>>,
}

impl Line {
    /// Without taking it. None if the other end is gone.
    pub async fn first_byte(&mut self) -> Option<u8> {
        let mut byte = [0];
        self.stream.peek(&mut byte).await.is_ok_and(|size| size == 1).then_some(byte[0])
    }

    fn check(&mut self, context: &mut Context) -> std::io::Result<()> {
        if let Some(cut) = &mut self.cut
            && cut.as_mut().poll(context).is_pending()
        {
            return Ok(());
        }
        self.cut = None;
        Err(ErrorKind::ConnectionAborted.into())
    }
}

impl AsyncRead for Line {
    fn poll_read(mut self: Pin<&mut Self>, context: &mut Context, buffer: &mut ReadBuf) -> Poll<std::io::Result<()>> {
        self.check(context)?;
        Pin::new(&mut self.stream).poll_read(context, buffer)
    }
}

impl AsyncWrite for Line {
    fn poll_write(mut self: Pin<&mut Self>, context: &mut Context, data: &[u8]) -> Poll<std::io::Result<usize>> {
        self.check(context)?;
        Pin::new(&mut self.stream).poll_write(context, data)
    }

    fn poll_flush(mut self: Pin<&mut Self>, context: &mut Context) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.stream).poll_flush(context)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, context: &mut Context) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.stream).poll_shutdown(context)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_download_can_go_on() {
        let part = |range: &str| {
            let headers = HeaderMap::from_iter([(header::RANGE, range.parse().unwrap())]);
            part_of(&headers, 100)
        };
        assert_eq!((part("bytes=40-"), part("bytes=0-0"), part("bytes=90-500")), (Some(40..100), Some(0..1), Some(90..100)));
        assert_eq!(part("bytes=-10"), Some(90..100));
        for all in ["bytes=100-", "bytes=9-3", "bytes=0-1,5-6", "bytes=-", "bytes=-0", "lines=1-2"] {
            assert_eq!(part(all), None, "{all}");
        }
        assert_eq!(part_of(&HeaderMap::new(), 100), None);
    }

    fn network(id: &str, address: [u8; 4]) -> Network {
        Network { id: id.into(), name: id.into(), address: address.into(), kind: firewall::PUBLIC, vpn: false }
    }

    /// The first line of the answer. None if nobody is there, or it was cut off.
    async fn ask(address: [u8; 4], port: u16, request: String) -> Option<String> {
        let mut line = TcpStream::connect((Ipv4Addr::from(address), port)).await.ok()?;
        line.write_all(request.as_bytes()).await.ok()?;
        let mut answer = [0; 12];
        line.read_exact(&mut answer).await.ok()?;
        Some(String::from_utf8_lossy(&answer).into())
    }

    /// As if this computer went from one network to another, with something on its way in each direction.
    #[tokio::test]
    async fn it_follows_from_network_to_network() {
        let data = std::env::temp_dir().join(format!("phone_drop_{}", host::random_id().unwrap()));
        std::fs::create_dir(&data).unwrap();
        std::fs::write(data.join("networks.json"), r#"{"home": "Home", "campus": "Campus"}"#).unwrap();
        let port = Ports::new(&data, 21_000).another().unwrap();
        let options = Options {
            port,
            data: data.clone(),
            folder: data.join("files"),
            use_clipboard: false,
            pretend: None,
            menus: Vec::new(),
            keys: None,
            tell: None,
            warn: None,
            tell_arrived: None,
            arguments: Vec::new(),
        };
        let app = App::start(options).await.unwrap();
        let _ = std::panic::take_hook(); // failures belong on the screen here, not in the log
        let (home, cafe) = ([127, 0, 0, 2], [127, 0, 0, 3]);
        let (key, code) = {
            let mut now = app.now();
            let code = now.phones.code().unwrap();
            (now.phones.link(&code, home.into(), "iPhone").unwrap().unwrap(), code)
        };
        let hello = || format!("GET /{key}/box HTTP/1.1\r\nHost: x\r\n\r\n");
        let ok = Some("HTTP/1.1 200".to_string());

        app.follow(vec![network("home", home), network("cafe", cafe)], true).await;
        assert_eq!(ask(home, port, hello()).await, ok);
        assert_eq!(ask(cafe, port, hello()).await, None, "Wi-Fi and cable at once, and only one is approved");

        let mut upload = TcpStream::connect((Ipv4Addr::from(home), port)).await.unwrap();
        upload
            .write_all(format!("POST /{key}/send HTTP/1.1\r\nHost: x\r\nContent-Length: 9000000\r\n\r\nhalf").as_bytes())
            .await
            .unwrap();
        let until = async |coming: bool| {
            let turned = async { while app.arrivals.is_anything_coming() != coming { sleep(Duration::from_millis(20)).await } };
            timeout(Duration::from_secs(20), turned).await.expect("an upload didn't begin or end");
        };
        until(true).await;
        // The other one gives this computer the same address. What was coming in is not for there.
        app.follow(vec![network("cafe", home)], true).await;
        let mut rest = Vec::new();
        let cut = timeout(Duration::from_secs(10), upload.read_to_end(&mut rest)).await;
        assert!(cut.is_ok_and(|_| !String::from_utf8_lossy(&rest).contains(" 200 ")));
        assert_eq!(ask(home, port, hello()).await, None);
        until(false).await;

        // Back home with another address, and then the same one again after it was away for a moment.
        app.follow(vec![network("home", cafe)], true).await;
        assert_eq!((ask(cafe, port, hello()).await, ask(home, port, hello()).await), (ok.clone(), None));
        app.sites.lock().await.values().for_each(|site| site.task.abort());
        sleep(Duration::from_millis(50)).await;
        app.follow(vec![network("home", cafe)], true).await;
        assert_eq!(ask(cafe, port, hello()).await, ok, "opened again");
        assert!(app.now().shut.is_none() && app.now().open.len() == 1);

        // Everyone on the internet could come in there, so it isn't even tried.
        app.follow(vec![network("campus", [8, 8, 8, 8])], true).await;
        assert_eq!(app.now().shut, Some(Shut::Address));
        assert_eq!(ask(cafe, port, format!("GET /{code}/ HTTP/1.1\r\nHost: x\r\n\r\n")).await, None);
        app.follow(Vec::new(), true).await;
        assert!(app.now().shut.is_none() && app.now().open.is_empty() && app.now().phones.list.len() == 1);
        let _ = std::fs::remove_dir_all(data);
    }

    #[test]
    fn times_from_the_phone_are_compared() {
        let between = |from, to| seconds_between(from, to);
        assert_eq!(between("2026-12-26-18-40-05", "2026-12-26-18-41-10"), Some(65));
        assert_eq!(between("2026-12-31-23-59-50", "2027-01-01-00-00-20"), Some(30));
        assert_eq!(between("2028-02-28-23-59-59", "2028-03-01-00-00-00"), Some(86401));
        assert_eq!(between("2027-02-28-23-59-59", "2027-03-01-00-00-00"), Some(1));
        assert_eq!(between("2025-12-26-18-40-05", "2026-12-26-18-40-05"), Some(365 * 86400));
        for bad in ["", "2026-12-26", "2026-13-26-18-40-05", "99999999999999999999-1-1-1-1-1", "x"] {
            assert_eq!(between(bad, "2026-12-26-18-40-05"), None);
        }
    }
}
