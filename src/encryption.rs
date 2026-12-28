//! Encryption between phone and laptop, for those who turn it on. No company vouches for a computer at home,
//! so this one makes an authority of its own, and the phone is told to trust it.
//!
//! That is a lot to ask, so there is as little to it as possible: the authority only counts for this
//! computer's name, and its key exists just long enough to sign the certificates below. Nobody can make more
//! of them, not even this computer.

use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::Duration;

use rcgen::{
    BasicConstraints, CertificateParams, CidrSubnet, DnType, ExtendedKeyUsagePurpose, GeneralSubtree, IsCa, Issuer, KeyPair, KeyUsagePurpose,
    NameConstraints, PKCS_ECDSA_P256_SHA256, date_time_ymd,
};
use rustls::ServerConfig;
use rustls::crypto::ring;
use rustls::pki_types::{CertificateDer, PrivatePkcs8KeyDer};
use rustls::server::{ClientHello, ResolvesServerCert};
use rustls::sign::CertifiedKey;
use serde::{Deserialize, Serialize};
use tokio_rustls::TlsAcceptor;
use windows::Win32::Foundation::{HLOCAL, LocalFree};
use windows::Win32::Security::Cryptography::*;
use windows::core::PCWSTR;

use crate::host;
use crate::journal::log;
use crate::news::{from_hex, hex, sha256};

const DAY: u64 = 24 * 60 * 60;
/// iPhones refuse certificates that are good for more than 825 days.
const LASTS: u64 = 800 * DAY;
/// So there are several, one after the other: together more than eight years.
const NEXT: u64 = 770 * DAY;
const HOW_MANY: u64 = 4;

/// What is on the disk, readable for this person on this computer only.
#[derive(Serialize, Deserialize)]
struct Saved {
    /// The address that it is all for.
    name: String,
    authority: String,
    servers: Vec<Server>,
}

#[derive(Serialize, Deserialize)]
struct Server {
    /// Seconds since 1970.
    from: u64,
    until: u64,
    certificate: String,
    key: String,
}

struct Ready {
    id: String,
    /// The only one that the certificate is good for.
    name: String,
    authority: Vec<u8>,
    accept: TlsAcceptor,
}

/// Off unless its file is there.
pub struct Encryption {
    file: PathBuf,
    ready: RwLock<Option<Arc<Ready>>>,
}

/// The address phones know this computer by. The certificate is for that, and not for numbers, which change.
fn own_address() -> Result<String, String> {
    let why = "Phones can't look up this laptop's name, and encryption needs that. In Windows, give it a name with only plain letters, digits and hyphens.";
    host::as_address(&host::name()).ok_or(why.into())
}

impl Encryption {
    pub fn open(data: &Path) -> Self {
        let new = Self { file: data.join("certificate.bin"), ready: RwLock::default() };
        if new.file.exists() {
            let ready = new.read().or_else(|why| {
                log(format!("needs a new certificate, and phones have to be linked with it again: {why}"));
                new.make()
            });
            match ready {
                Ok(ready) => *new.ready.write().unwrap() = Some(ready.into()),
                Err(why) => log(format!("could not make a certificate: {why}")),
            }
        }
        new
    }

    fn read(&self) -> Result<Ready, String> {
        let saved = std::fs::read(&self.file).map_err(|error| error.to_string())?;
        let saved = for_this_person(&saved, false).map_err(|error| error.to_string())?;
        let saved: Saved = serde_json::from_slice(&saved).map_err(|error| error.to_string())?;
        if saved.name != own_address()? {
            return Err("the laptop has a new name".into());
        }
        if saved.servers.last().is_none_or(|last| last.until <= host::now() as u64) {
            return Err("the old one has run out".into());
        }
        saved.prepare()
    }

    fn make(&self) -> Result<Ready, String> {
        let saved = Saved::new(own_address()?, host::now() as u64)?;
        let ready = saved.prepare()?;
        let text = serde_json::to_vec(&saved).map_err(|error| error.to_string())?;
        let kept = for_this_person(&text, true).map_err(|error| error.to_string())?;
        let new = self.file.with_extension("tmp");
        std::fs::write(&new, kept).and_then(|()| std::fs::rename(new, &self.file)).map_err(|error| error.to_string())?;
        Ok(ready)
    }

    /// Phones that were linked with a certificate need it, so turning it off ends that for good.
    pub fn set(&self, on: bool) -> Result<(), String> {
        if on == self.is_on() {
            return Ok(());
        }
        let ready = if on {
            Some(self.make()?.into())
        } else {
            std::fs::remove_file(&self.file).map_err(|error| error.to_string())?;
            None
        };
        *self.ready.write().unwrap() = ready;
        log(format!("turned encryption {}", if on { "on" } else { "off" }));
        Ok(())
    }

    fn ready(&self) -> Option<Arc<Ready>> {
        self.ready.read().unwrap().clone()
    }

    pub fn is_on(&self) -> bool {
        self.ready().is_some()
    }

    pub fn accept(&self) -> Option<TlsAcceptor> {
        self.ready().map(|ready| ready.accept.clone())
    }

    /// Phones remember the one they were linked with.
    pub fn id(&self) -> Option<String> {
        self.ready().map(|ready| ready.id.clone())
    }

    /// The same place, encrypted. `host` is what the phone called it, with the port.
    pub fn address(&self, host: &str) -> Option<String> {
        let port = host.rsplit_once(':').map_or("80", |(_, port)| port);
        self.ready().map(|ready| format!("https://{}:{port}", ready.name))
    }

    /// What iPhones install.
    pub fn profile(&self) -> Option<String> {
        self.ready().map(|ready| profile(&host::name(), &ready.id, &ready.authority))
    }
}

fn good_for(about: &mut CertificateParams, from: u64, until: u64) {
    let date = |at| date_time_ymd(1970, 1, 1) + Duration::from_secs(at);
    (about.not_before, about.not_after) = (date(from), date(until));
}

/// Who vouches for this computer. It can do so for this one name only.
fn authority(name: &str, start: u64) -> Result<(String, Issuer<'static, KeyPair>), rcgen::Error> {
    let mut about = CertificateParams::default();
    about.distinguished_name.push(DnType::CommonName, format!("Phone Drop on {}", host::name()));
    good_for(&mut about, start, start + (HOW_MANY - 1) * NEXT + LASTS);
    about.is_ca = IsCa::Ca(BasicConstraints::Constrained(0));
    about.key_usages = vec![KeyUsagePurpose::KeyCertSign];
    about.name_constraints = Some(NameConstraints {
        permitted_subtrees: vec![GeneralSubtree::DnsName(name.into())],
        // What isn't mentioned would be allowed.
        excluded_subtrees: vec![GeneralSubtree::IpAddress(CidrSubnet::V4([0; 4], [0; 4])), GeneralSubtree::IpAddress(CidrSubnet::V6([0; 16], [0; 16]))],
    });
    let key = KeyPair::generate_for(&PKCS_ECDSA_P256_SHA256)?;
    let certificate = hex(about.self_signed(&key)?.der());
    Ok((certificate, Issuer::new(about, key)))
}

fn server(name: &str, from: u64, authority: &Issuer<KeyPair>) -> Result<Server, rcgen::Error> {
    let mut about = CertificateParams::new([name.to_string()])?;
    about.distinguished_name.push(DnType::CommonName, name);
    good_for(&mut about, from, from + LASTS);
    about.key_usages = vec![KeyUsagePurpose::DigitalSignature];
    about.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
    about.use_authority_key_identifier_extension = true;
    let key = KeyPair::generate_for(&PKCS_ECDSA_P256_SHA256)?;
    let certificate = hex(about.signed_by(&key, authority)?.der());
    Ok(Server { from, until: from + LASTS, certificate, key: hex(&key.serialize_der()) })
}

impl Saved {
    fn new(name: String, now: u64) -> Result<Self, String> {
        let start = now.saturating_sub(DAY); // the phone's clock may be a little behind
        let made = authority(&name, start).and_then(|(authority, signs)| {
            let servers = (0..HOW_MANY).map(|number| server(&name, start + number * NEXT, &signs)).collect::<Result<_, _>>()?;
            Ok((authority, servers))
            // Here the authority's key is gone. It was never written anywhere.
        });
        let (authority, servers) = made.map_err(|error| format!("could not make a certificate for {name}: {error}"))?;
        Ok(Self { name, authority, servers })
    }

    fn prepare(&self) -> Result<Ready, String> {
        let bytes = |text: &str| from_hex(text).ok_or("the certificate is damaged");
        let mut servers = Vec::new();
        for server in &self.servers {
            let key = PrivatePkcs8KeyDer::from(bytes(&server.key)?).into();
            let key = ring::sign::any_ecdsa_type(&key).map_err(|error| error.to_string())?;
            let certificate = vec![CertificateDer::from(bytes(&server.certificate)?)];
            servers.push((server.from, Arc::new(CertifiedKey::new(certificate, key))));
        }
        // It warns that ring isn't ready for quantum computers. The library that is would double this program.
        #[allow(deprecated)]
        let known = ring::default_provider();
        let settings = ServerConfig::builder_with_provider(known.into()).with_safe_default_protocol_versions();
        let settings = settings.map_err(|error| error.to_string())?.with_no_client_auth();
        let mut settings = settings.with_cert_resolver(Arc::new(ByDate(servers)));
        settings.alpn_protocols = vec![b"http/1.1".into()];
        settings.send_tls13_tickets = 0; // nothing to remember about who was here
        let authority = bytes(&self.authority)?;
        Ok(Ready { id: sha256(&authority)[..32].into(), name: self.name.clone(), authority, accept: Arc::new(settings).into() })
    }
}

/// The newest one that is already good.
#[derive(Debug)]
struct ByDate(Vec<(u64, Arc<CertifiedKey>)>);

impl ResolvesServerCert for ByDate {
    fn resolve(&self, _: ClientHello) -> Option<Arc<CertifiedKey>> {
        let now = host::now() as u64;
        let good = self.0.iter().rev().find(|(from, _)| *from <= now).or(self.0.first());
        good.map(|(_, key)| key.clone())
    }
}

/// Locks it with this person's Windows password, or opens it again.
fn for_this_person(data: &[u8], lock: bool) -> windows::core::Result<Vec<u8>> {
    let given = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as _ };
    let mut made = CRYPT_INTEGER_BLOB::default();
    unsafe {
        if lock {
            CryptProtectData(&given, PCWSTR::null(), None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut made)?;
        } else {
            CryptUnprotectData(&given, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut made)?;
        }
        let copy = std::slice::from_raw_parts(made.pbData, made.cbData as usize).to_vec();
        LocalFree(Some(HLOCAL(made.pbData as _)));
        Ok(copy)
    }
}

/// With its own explanation, and the same for every certificate of this computer, so that a new one takes the
/// place of the one before.
fn profile(computer: &str, id: &str, authority: &[u8]) -> String {
    let computer = crate::server::escaped(computer);
    let mark = |first: &str| format!("{first}{}-{}-{}-{}-{}", &id[1..8], &id[8..12], &id[12..16], &id[16..20], &id[20..32]).to_uppercase();
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>PayloadType</key><string>Configuration</string>
<key>PayloadVersion</key><integer>1</integer>
<key>PayloadIdentifier</key><string>phonedrop.{computer}</string>
<key>PayloadUUID</key><string>{}</string>
<key>PayloadDisplayName</key><string>Phone Drop on {computer}</string>
<key>PayloadDescription</key><string>Lets this phone recognise {computer}, so that what you send there with Phone Drop is encrypted. It counts for that one computer and for no website. You can remove it at any time.</string>
<key>PayloadContent</key><array><dict>
<key>PayloadType</key><string>com.apple.security.root</string>
<key>PayloadVersion</key><integer>1</integer>
<key>PayloadIdentifier</key><string>phonedrop.{computer}.certificate</string>
<key>PayloadUUID</key><string>{}</string>
<key>PayloadDisplayName</key><string>Phone Drop on {computer}</string>
<key>PayloadCertificateFileName</key><string>Phone Drop.cer</string>
<key>PayloadContent</key><data>{}</data>
</dict></array>
</dict></plist>
"#,
        mark("a"),
        mark("b"),
        base64(authority)
    )
}

fn base64(data: &[u8]) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut text = String::new();
    for three in data.chunks(3) {
        let bits = three.iter().fold(0u32, |bits, &byte| bits << 8 | byte as u32) << (8 * (3 - three.len()));
        for at in 0..4 {
            text.push(if at <= three.len() { LETTERS[(bits >> (18 - 6 * at)) as usize & 63] as char } else { '=' });
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use rustls::client::WebPkiServerVerifier;
    use rustls::client::danger::ServerCertVerifier;
    use rustls::pki_types::{ServerName, UnixTime};

    use super::*;

    const NOW: u64 = 1_800_000_000;

    /// As a phone does that trusts this authority.
    fn accepts(authority: &str, server: &Server, name: &'static str, at: u64) -> bool {
        #[allow(deprecated)]
        let known = Arc::new(ring::default_provider());
        let mut trusted = rustls::RootCertStore::empty();
        trusted.add(from_hex(authority).unwrap().into()).unwrap();
        let phone = WebPkiServerVerifier::builder_with_provider(trusted.into(), known).build().unwrap();
        let shown = CertificateDer::from(from_hex(&server.certificate).unwrap());
        let at = UnixTime::since_unix_epoch(Duration::from_secs(at));
        phone.verify_server_cert(&shown, &[], &ServerName::try_from(name).unwrap(), &[], at).is_ok()
    }

    #[test]
    fn it_counts_for_one_name() {
        let made = Saved::new("laptop.local".into(), NOW).unwrap();
        let first = &made.servers[0];
        assert!(accepts(&made.authority, first, "laptop.local", NOW));
        assert!(!accepts(&made.authority, first, "other.local", NOW));
        let other = Saved::new("laptop.local".into(), NOW).unwrap();
        assert!(!accepts(&other.authority, first, "laptop.local", NOW), "another laptop with the same name");

        // Even with the key that is thrown away.
        let (authority, signs) = authority("laptop.local", NOW).unwrap();
        assert!(accepts(&authority, &server("laptop.local", NOW, &signs).unwrap(), "laptop.local", NOW));
        for name in ["other.local", "local", "example.com", "laptop.local.example.com", "192.168.1.2", "::1"] {
            assert!(!accepts(&authority, &server(name, NOW, &signs).unwrap(), name, NOW), "{name}");
        }
    }

    #[test]
    fn there_is_always_a_good_one_for_eight_years() {
        let made = Saved::new("laptop.local".into(), NOW).unwrap();
        assert!(made.servers.iter().all(|server| server.until - server.from <= 825 * DAY));
        for day in 0..8 * 365 {
            let now = NOW + day * DAY;
            let shown = made.servers.iter().rev().find(|server| server.from <= now).unwrap();
            assert!(accepts(&made.authority, shown, "laptop.local", now), "day {day}");
        }
        assert!(made.prepare().is_ok());
    }

    #[test]
    fn it_is_kept_for_this_person() {
        let folder = std::env::temp_dir().join(format!("phonedrop_test_{}", host::random_id().unwrap()));
        std::fs::create_dir(&folder).unwrap();
        let off = Encryption::open(&folder);
        assert!(!off.is_on() && off.profile().is_none() && off.address("x:1").is_none());
        off.set(true).unwrap();
        let (id, kept) = (off.id().unwrap(), std::fs::read(&off.file).unwrap());
        assert!(!String::from_utf8_lossy(&kept).contains("servers") && for_this_person(&kept, false).is_ok());
        assert_eq!(Encryption::open(&folder).id().as_ref(), Some(&id), "after a restart");
        assert_eq!(off.address("10.0.0.2:8765"), Some(format!("https://{}:8765", own_address().unwrap())));

        // The laptop was renamed, or somebody else's file was put there.
        let other = serde_json::to_vec(&Saved::new("old.local".into(), NOW).unwrap()).unwrap();
        for file in [for_this_person(&other, true).unwrap(), b"damaged".into()] {
            std::fs::write(&off.file, file).unwrap();
            let new = Encryption::open(&folder);
            assert!(new.is_on() && new.id().unwrap() != id && new.ready().unwrap().name == own_address().unwrap());
        }
        off.set(false).unwrap();
        assert!(!off.is_on() && !Encryption::open(&folder).is_on());
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn base64_as_others_do_it() {
        assert_eq!([&b""[..], b"f", b"fo", b"foo", b"foob\xff"].map(base64), ["", "Zg==", "Zm8=", "Zm9v", "Zm9vYv8="]);
    }
}
