//! The web server. It has two sides that share nothing but the port:
//!
//! - `localhost`, for this computer's own browser: the page with everything on it.
//! - The address on each network the person has approved, for phones: each needs its own key, and can
//!   send things and collect what is waiting. It can't see the inbox, Downloads or anything else.
//!
//! On any other network nothing is listening.

use std::collections::{HashMap, HashSet};
use std::io::{ErrorKind, Read, SeekFrom};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard, mpsc};
use std::task::{Context, Poll};
use std::time::Duration;

use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::connect_info::Connected;
use axum::extract::{ConnectInfo, Path as UrlPath, Request, State};
use axum::http::{HeaderMap, StatusCode, Uri, header};
use axum::middleware::{Next, from_fn, from_fn_with_state};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use axum::serve::{IncomingStream, Listener};
use futures_util::StreamExt;
use futures_util::stream::unfold;
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, percent_decode_str, utf8_percent_encode};
use qrcodegen::{QrCode, QrCodeEcc};
use serde_json::json;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncSeekExt, AsyncWrite, AsyncWriteExt, ReadBuf};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Notify, oneshot, watch};
use tokio::task::{JoinHandle, spawn_blocking};
use tokio::time::{Instant, sleep, timeout};

use crate::inbox::{Inbox, free_name, safe_name};
use crate::journal::log;
use crate::networks::{Approved, Network};
use crate::outbox::{Outbox, Waiting};
use crate::phones::{Phones, name_of};
use crate::places::Places;
use crate::update::{Tell, Updates};
use crate::zip::{Entry, Zip};
use crate::{autostart, firewall, here, host, picture};

pub const LARGEST: u64 = 5 << 30;
/// Never fill the disk completely.
const SPARE: u64 = 1 << 30;
/// Seconds in which running the Shortcut means "send the screenshot I just took".
const FRESH: i64 = 120;
/// Longer texts go to the phone as a file. Few apps there take one that long, and a page shows it slowly.
const LONGEST_TEXT: u64 = 1 << 20;
/// How long an upload may stand still.
const PATIENCE: Duration = Duration::from_secs(60);

/// What a phone reads when its address isn't good (any more).
const NOT_LINKED: &str = "This address doesn't work any more. Open Phone Drop on the laptop and scan its code to get a new one.";

const LAPTOP_PAGE: &str = include_str!("../web/laptop.html");
const PHONE_PAGE: &str = include_str!("../web/phone.html");
const ICON: &[u8] = include_bytes!("../assets/icon_32.png");
/// Signed, or a phone won't add them. See shortcuts/make.py.
const SHORTCUT: &[u8] = include_bytes!("../shortcuts/Phone Drop.shortcut");
/// Its iCloud link: one tap less than the file above, which is used while this is empty.
const LINK: &str = include_str!("../shortcuts/link.txt");

const IN_ADDRESS: &AsciiSet = &NON_ALPHANUMERIC.remove(b'-').remove(b'.').remove(b'_');

pub struct Options {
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
    /// What a newer version is started with.
    pub arguments: Vec<String>,
}

struct Now {
    phones: Phones,
    approved: Approved,
    /// The ones this computer is on.
    networks: Vec<Network>,
    /// Windows Firewall keeps phones out.
    blocked: bool,
    /// When the screenshot was taken that the phone was last told to send, or could choose to.
    offered: Option<String>,
    /// The same, once something was sent. It isn't offered again.
    handled: Option<String>,
}

pub struct App {
    port: u16,
    data: PathBuf,
    folder: PathBuf,
    pretend: Option<Ipv4Addr>,
    places: Places,
    keys: Option<&'static str>,
    updates: Updates,
    arguments: Vec<String>,
    inbox: Inbox,
    outbox: Outbox,
    now: Mutex<Now>,
    sites: tokio::sync::Mutex<HashMap<(Ipv4Addr, String), Site>>,
    look_again: Notify,
    /// The thread that asks Windows about networks and the firewall.
    windows: mpsc::Sender<Job>,
}

type Job = Box<dyn FnOnce() + Send>;

impl App {
    /// Err says why it can't start, for the person to read.
    pub async fn start(options: Options) -> Result<Arc<Self>, String> {
        let Options { port, data, folder, use_clipboard, pretend, menus, keys, tell, arguments } = options;
        let place = data.display().to_string();
        let unusable = |error: std::io::Error| format!("Phone Drop can't save its settings in {place}.\n\n{error}");
        std::fs::create_dir_all(data.join("tmp")).map_err(unusable)?;
        crate::journal::open(&data);
        for left in std::fs::read_dir(data.join("tmp")).map_err(unusable)?.flatten() {
            let _ = std::fs::remove_file(left.path()); // uploads that were cut off
        }
        let inbox = Inbox::open(&data, folder.clone(), use_clipboard).map_err(unusable)?;
        let outbox = Outbox::open(&data).map_err(unusable)?;

        let places = Places::open(menus, &data.join("menus.txt"));
        let updates = Updates::open(&data, tell);

        let (windows, jobs) = mpsc::channel::<Job>();
        std::thread::spawn(move || {
            host::prepare_thread();
            jobs.into_iter().for_each(|job| job());
        });
        let now = Now {
            phones: Phones::open(&data.join("phones.json")),
            approved: Approved::open(&data.join("networks.json")),
            networks: Vec::new(),
            blocked: false,
            offered: None,
            handled: None,
        };
        let app = Arc::new(Self {
            port,
            data,
            folder,
            pretend,
            places,
            keys,
            updates,
            arguments,
            inbox,
            outbox,
            now: Mutex::new(now),
            sites: Default::default(),
            look_again: Notify::new(),
            windows,
        });
        let own = Site::open(Ipv4Addr::LOCALHOST, port, app.clone().laptop_side()).await.map_err(|error| {
            format!("Another program is using port {port}, maybe an older Phone Drop. Close it and open this one again.\n\n{error}")
        })?;
        std::mem::forget(own); // it stays open until the program ends
        log(format!("started on port {port}"));
        Ok(app)
    }

    fn now(&self) -> MutexGuard<'_, Now> {
        self.now.lock().unwrap()
    }

    async fn ask_windows<T: Send + 'static>(&self, job: impl FnOnce() -> T + Send + 'static) -> Option<T> {
        let (sender, answer) = oneshot::channel();
        let _ = self.windows.send(Box::new(move || drop(sender.send(job()))));
        answer.await.ok()
    }

    // ---------------------------------------------------------------------- networks

    pub async fn serve(self: Arc<Self>) {
        let me = self.clone();
        host::when_network_changes(move || me.look_again.notify_one());
        let me = self.clone();
        tokio::spawn(async move { me.updates.watch().await });
        let settle = Duration::from_secs(20);
        let mut busy_until = Instant::now() + settle;
        loop {
            // Not knowing where we are counts as not approved.
            let mut here = self.ask_windows(here::connected).await.and_then(Result::ok).unwrap_or_default();
            let name = "Test network".to_string();
            here.extend(self.pretend.map(|address| Network { id: "test".into(), name, address }));
            self.follow(here).await;
            // Windows needs a moment to recognise a new network. After that, wait until it changes.
            let pause = Duration::from_secs(if Instant::now() < busy_until || self.now().blocked { 2 } else { 60 });
            if timeout(pause, self.look_again.notified()).await.is_ok() {
                busy_until = Instant::now() + settle;
            }
        }
    }

    /// Listens on approved networks only, and stops the moment this computer is on a different one.
    async fn follow(self: &Arc<Self>, here: Vec<Network>) {
        let mut sites = self.sites.lock().await;
        let wanted: HashSet<(Ipv4Addr, String)> = {
            let mut now = self.now();
            for network in here.iter().filter(|network| !now.networks.contains(network)) {
                let answer = if now.approved.has(network) { "approved" } else { "not approved, staying off" };
                log(format!("on \"{}\": {answer}", network.name));
            }
            now.networks = here;
            let approved = now.networks.iter().filter(|network| now.approved.has(network));
            approved.map(|network| (network.address, network.id.clone())).collect()
        };
        let dropped: Vec<_> = sites.keys().filter(|place| !wanted.contains(place)).cloned().collect();
        for place in dropped {
            if let Some(site) = sites.remove(&place) {
                site.close().await; // and with it every phone there
            }
        }
        let (mut blocked, port) = (false, self.port);
        for place in wanted {
            if sites.contains_key(&place) {
                continue;
            }
            // Listening without a rule would make Windows show its own, more confusing question.
            let lets_in = move || firewall::lets_phones_in(port).unwrap_or(true);
            if !place.0.is_loopback() && !self.ask_windows(lets_in).await.unwrap_or(true) {
                blocked = true;
                continue;
            }
            match Site::open(place.0, port, self.clone().phone_side()).await {
                Ok(site) => {
                    sites.insert(place, site);
                }
                Err(error) => log(format!("could not listen on {} yet: {error}", place.0)), // tried again later
            }
        }
        self.now().blocked = blocked;
    }

    /// After the person changed something about networks.
    async fn follow_now(self: &Arc<Self>) {
        let here = self.now().networks.clone();
        self.follow(here).await;
        self.look_again.notify_one();
    }

    /// Ends with this program quitting and the newer one taking its place.
    async fn update(&self) -> Result<(), String> {
        let done = async {
            let program = self.updates.get().await?;
            if std::fs::read_dir(self.data.join("tmp")).is_ok_and(|mut coming| coming.next().is_some()) {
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

    /// Writes what is coming in to a file of its own, so that long videos don't fill the memory.
    async fn save_upload(&self, headers: &HeaderMap, body: Body) -> Result<Upload, String> {
        let check = |size: u64| {
            if size > LARGEST {
                return Err("it is larger than 5 GB".to_string());
            }
            // Room for the upload and then for the copy that is kept.
            let free = host::free_space(&self.data).min(host::free_space(&self.folder));
            if free < 2 * size + SPARE { Err("the laptop does not have enough free space".into()) } else { Ok(()) }
        };
        let announced = headers.get(header::CONTENT_LENGTH).and_then(|size| size.to_str().ok()?.parse().ok());
        check(announced.unwrap_or(0))?;

        let id = host::random_id().map_err(|error| error.to_string())?;
        let upload = Upload(self.data.join("tmp").join(id));
        let failed = |error: std::io::Error| format!("the laptop can't save it: {error}");
        let mut file = tokio::fs::File::create_new(&upload.0).await.map_err(failed)?;
        let (mut stream, mut size, mut checked) = (body.into_data_stream(), 0u64, 0u64);
        while let Some(part) = timeout(PATIENCE, stream.next()).await.map_err(|_| "the upload stopped")? {
            let part = part.map_err(|_| "the upload was cut off")?;
            size += part.len() as u64;
            if announced.is_none() && size - checked > 64 << 20 {
                check(size)?;
                checked = size;
            }
            file.write_all(&part).await.map_err(failed)?;
        }
        file.flush().await.map_err(failed)?;
        if size == 0 { Err("nothing was sent".into()) } else { Ok(upload) }
    }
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
        (header::CACHE_CONTROL, "no-store"),
        (header::CONTENT_SECURITY_POLICY, rules),
    ] {
        answer.headers_mut().insert(name, value.parse().unwrap());
    }
    answer
}

// ----------------------------------------------------------------- the phone's side

impl App {
    fn phone_side(self: Arc<Self>) -> Router {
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
            .route("/{key}/done/{id}", post(phone_done))
            .route_layer(from_fn_with_state(self.clone(), with_key))
            .route("/", get(front_door))
            .fallback(elsewhere)
            .layer(from_fn(careful))
            .with_state(self)
    }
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
    if app.now().phones.know(&key) {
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
    sleep(Duration::from_secs(1)).await;
    // Running the Shortcut on its own asks this first, and then has the person scan the code.
    if wish == "waiting" {
        return refuse(StatusCode::FORBIDDEN, json!({ "unlinked": "This phone isn't linked any more." }).to_string());
    }
    refuse(StatusCode::FORBIDDEN, NOT_LINKED)
}

/// However the phone got here, it will find us the same way again.
fn phone_address(headers: &HeaderMap, key: &str) -> String {
    format!("http://{}/{key}/", host_of(headers))
}

async fn phone_page(headers: HeaderMap, UrlPath(key): UrlPath<String>) -> Response {
    let address = phone_address(&headers, &key);
    let link = format!("phonedrop:{address}");
    let link = utf8_percent_encode(&link, NON_ALPHANUMERIC);
    let link = format!("shortcuts://run-shortcut?name=Phone%20Drop&amp;input=text&amp;text={link}");
    let add = match LINK.trim() {
        icloud if icloud.starts_with("https://www.icloud.com/shortcuts/") => icloud,
        _ if SHORTCUT.is_empty() => "",
        _ => "Phone%20Drop.shortcut",
    };
    let page = PHONE_PAGE.replace("{{name}}", &escaped(&host::name())).replace("{{address}}", &escaped(&address));
    let page = page.replace("{{limit}}", &LARGEST.to_string());
    Html(page.replace("{{link}}", &link).replace("{{add}}", add)).into_response()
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
async fn from_phone(State(app): Shared, headers: HeaderMap, body: Body) -> Answer {
    let refused = |why: String| refuse(StatusCode::BAD_REQUEST, format!("Not sent: {why}."));
    let upload = app.save_upload(&headers, body).await.map_err(refused)?;
    let kind = headers.get(header::CONTENT_TYPE).and_then(|kind| kind.to_str().ok()).unwrap_or("").to_string();
    let asked = app.clone();
    let keep = move || {
        let file = std::fs::File::open(&upload.0).map_err(|error| error.to_string())?;
        // Nobody else writes to it: it is ours, and complete.
        let body = unsafe { memmap2::Mmap::map(&file) }.map_err(|error| error.to_string())?;
        app.inbox.receive(&kind, &body)
        // The mapping ends here, before the upload is removed.
    };
    let kept = spawn_blocking(keep).await.unwrap_or_else(|_| Err("something went wrong on the laptop".into()));
    let item = kept.map_err(refused)?;
    {
        let mut now = asked.now();
        now.handled = now.offered.take().or(now.handled.take());
    }
    Ok(item.name.map_or("The text is ready to paste.".into(), |name| format!("{name} is in Downloads.")).into_response())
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
}

impl Drop for Receipt {
    fn drop(&mut self) {
        match &self.part {
            Some(part) => self.ids.iter().for_each(|id| self.app.outbox.had(id, part.clone(), &self.phone)),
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
    let receipt = Receipt { app, phone, ids: texts, left: text.len() as u64, part: None };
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
    let receipt = Receipt { app, phone, ids, left: size, part: Some(part.start..part.start) };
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
    let (mut entries, mut ids) = (Vec::<Entry>::new(), Vec::new());
    for item in app.outbox.waiting_for(&phone).into_iter().rev().filter(|item| item.path.is_some()) {
        let taken = |name: &str| entries.iter().any(|entry| entry.name.eq_ignore_ascii_case(name));
        let name = free_name(&item.name, taken);
        entries.push(Entry { name, path: item.path, size: item.size, sum: None, changed: host::local_time_of(item.at) });
        ids.push(item.id);
    }
    if entries.is_empty() {
        return Err(refuse(StatusCode::NOT_FOUND, "Nothing is waiting on the laptop."));
    }
    let zip = Zip::new(entries);
    let size = zip.size();
    let receipt = Receipt { app, phone, ids, left: size, part: None };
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
    let named = ["localhost", "127.0.0.1"].iter().any(|name| host == format!("{name}:{}", app.port));
    let ours = request.method() == "GET" || request.headers().get("x-phone-drop").is_some_and(|value| value == "1");
    if !named || !ours {
        return refuse(StatusCode::FORBIDDEN, "Not allowed");
    }
    next.run(request).await
}

async fn state(State(app): Shared) -> Response {
    let (networks, blocked, phones, code) = {
        let mut now = app.now();
        let code = now.phones.number();
        let mut seen = HashSet::new();
        let here = now.networks.iter().filter(|network| seen.insert(network.id.clone()));
        let mut rows: Vec<_> = here
            .map(|network| json!({ "id": network.id, "name": network.name, "here": true, "approved": now.approved.has(network) }))
            .collect();
        let away = now.approved.names.iter().filter(|(id, _)| !seen.contains(*id));
        rows.extend(away.map(|(id, name)| json!({ "id": id, "name": name, "here": false, "approved": true })));
        let phones = now.phones.list.iter();
        let chosen = now.phones.chosen().map(|phone| &phone.id);
        let phones = phones.map(|phone| {
            json!({ "id": phone.id, "name": phone.name, "linked": phone.linked, "used": phone.used, "chosen": chosen == Some(&phone.id) })
        });
        (rows, now.blocked, serde_json::Value::from_iter(phones), code)
    };
    let mut waiting = app.outbox.rows();
    // The page asks often, and shows only how a text begins.
    waiting.iter_mut().filter(|item| item.kind == "text").for_each(|item| item.name = item.name.chars().take(300).collect());
    let answer = json!({
        "name": host::name(),
        "networks": networks,
        "blocked": blocked,
        "phones": phones,
        "code": code,
        "startsByItself": autostart::is_on(),
        "inMenus": app.places.is_on(),
        "update": app.updates.for_page(),
        "keys": app.keys,
        "limit": LARGEST,
        "waiting": waiting,
        "items": app.inbox.rows(),
    });
    ([(header::CONTENT_TYPE, "application/json")], answer.to_string()).into_response()
}

/// What a new phone scans. It lets one phone in, so only this computer's browser gets it.
async fn code(State(app): Shared) -> Answer {
    let code = app.now().phones.code().map_err(failed)?;
    let address = format!("http://{}.local:{}/{code}/", host::name().to_lowercase(), app.port);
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
    let path = app.inbox.find(&id).and_then(|item| item.path).ok_or_else(not_found)?;
    let kind = picture::shown_as(&path).ok_or_else(not_found)?;
    let data = tokio::fs::read(path).await.map_err(|_| not_found())?;
    Ok(([(header::CONTENT_TYPE, kind)], data).into_response())
}

/// Says who gets it, if that is only one of several phones.
fn added(to: Option<String>) -> Response {
    to.map_or("ok".into(), |name| format!("for {name}")).into_response()
}

async fn send_text(State(app): Shared, headers: HeaderMap, body: Body) -> Answer {
    let (to, name) = app.for_whom().unzip();
    if headers.get(header::CONTENT_LENGTH).is_some_and(|size| size == "0") {
        return Err(refuse(StatusCode::BAD_REQUEST, "There is no text."));
    }
    let upload = app.save_upload(&headers, body).await;
    let upload = upload.map_err(|why| refuse(StatusCode::BAD_REQUEST, format!("The text was not added: {why}.")))?;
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
    let (to, for_name) = app.for_whom().unzip();
    let upload = app.save_upload(&headers, body).await;
    let upload = upload.map_err(|why| refuse(StatusCode::BAD_REQUEST, format!("{name} was not added: {why}.")))?;
    app.outbox.add_file(&safe_name(&name), &upload.0, to).map_err(failed)?;
    Ok(added(for_name))
}

async fn rename(State(app): Shared, UrlPath(id): UrlPath<String>, name: String) -> Answer {
    let renamed = app.now().phones.rename(&id, &name).map_err(failed)?;
    if renamed { Ok("ok".into_response()) } else { Err(refuse(StatusCode::BAD_REQUEST, "Give the phone a name.")) }
}

async fn act(State(app): Shared, UrlPath(action): UrlPath<String>) -> Answer {
    match action.as_str() {
        "folder" => host::open(&app.folder.to_string_lossy()),
        "allow-phones" => {
            // Windows asks the person, so this may take a while.
            let port = app.port;
            let asked = spawn_blocking(move || {
                host::prepare_thread();
                firewall::ask(port)
            });
            if !asked.await.unwrap_or(false) {
                return Err(refuse(StatusCode::CONFLICT, "Windows didn't get permission. Try again and click Yes."));
            }
            log("allowed through Windows Firewall");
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
        "in-menus" => app.places.set(id == "on").map_err(failed)?,
        "unsend" => app.outbox.remove(&id),
        "send-again" => app.outbox.send_again(&id, app.for_whom().unzip().0),
        "send-to" => app.now().phones.choose(&id).map_err(failed)?,
        "copy" | "show" | "remove" => {
            let item = app.inbox.find(&id).ok_or_else(not_found)?;
            match (action.as_str(), item.path.clone()) {
                ("remove", _) => app.inbox.remove(&id).map_err(failed)?,
                ("show", Some(path)) => {
                    app.ask_windows(move || host::show_in_folder(&path)).await.unwrap_or(Ok(())).map_err(failed)?;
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
    _open: watch::Sender<()>,
}

impl Site {
    async fn open(address: Ipv4Addr, port: u16, side: Router) -> std::io::Result<Self> {
        let listener = TcpListener::bind((address, port)).await?;
        let (open, watching) = watch::channel(());
        let task = tokio::spawn(async move {
            let _ = axum::serve(Door { listener, watching }, side.into_make_service_with_connect_info::<Caller>()).await;
        });
        Ok(Self { task, _open: open })
    }

    async fn close(self) {
        self.task.abort();
        let _ = self.task.await;
    }
}

/// Who is asking.
#[derive(Clone)]
struct Caller(IpAddr);

impl Connected<IncomingStream<'_, Door>> for Caller {
    fn connect_info(stream: IncomingStream<'_, Door>) -> Self {
        Self(stream.remote_addr().ip())
    }
}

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
struct Line {
    stream: TcpStream,
    /// Finishes when the site closes. None once it has.
    cut: Option<Pin<Box<dyn Future<Output = ()> + Send>>>,
}

impl Line {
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
