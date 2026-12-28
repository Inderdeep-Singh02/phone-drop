//! Windows Firewall keeps phones out until there is a rule for this program. Reading the rules is
//! free; changing them needs the person's OK, which Windows asks for itself.

use std::path::PathBuf;

use windows::Win32::Foundation::{CloseHandle, VARIANT_FALSE, VARIANT_TRUE};
use windows::Win32::NetworkManagement::WindowsFirewall::*;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, IDispatch};
use windows::Win32::System::Environment::ExpandEnvironmentStringsW;
use windows::Win32::System::Ole::IEnumVARIANT;
use windows::Win32::System::Threading::{GetExitCodeProcess, INFINITE, WaitForSingleObject};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Shell::{SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW};
use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;
use windows::core::{BSTR, HSTRING, Interface, PCWSTR, Result, w};

use crate::ports;

const NAME: &str = "Phone Drop app";
/// The kinds of network Windows knows, one bit each.
pub const COMPANY: i32 = 1;
pub const HOME: i32 = 2;
pub const PUBLIC: i32 = 4;
/// Phone hotspots count as public.
const PROFILES: i32 = HOME | PUBLIC;

/// What keeps phones out.
#[derive(Clone, Debug, PartialEq)]
pub enum Wall {
    /// Nobody has allowed it yet.
    NoRule,
    /// A rule against this program. Windows makes one when its own question is cancelled.
    AgainstUs,
    /// Somebody's rule that is against more than this program.
    Rule(String),
    /// "Block all incoming connections" is ticked.
    Everything,
    /// The company decides, and our rule leaves its networks out.
    Company,
}

impl Wall {
    /// Whether `ask` helps.
    pub fn can_be_opened(&self) -> bool {
        matches!(self, Self::NoRule | Self::AgainstUs)
    }
}

fn text(text: BSTR) -> String {
    String::from_utf16_lossy(&text)
}

fn this_program() -> PathBuf {
    std::env::current_exe().unwrap_or_default()
}

fn policy() -> Result<INetFwPolicy2> {
    unsafe { CoCreateInstance(&NetFwPolicy2, None, CLSCTX_INPROC_SERVER) }
}

/// What keeps phones on a network of this kind from reaching this program. None if nothing does.
pub fn wall(port: u16, profile: i32) -> Result<Option<Wall>> {
    let policy = policy()?;
    let kind = NET_FW_PROFILE_TYPE2(profile);
    unsafe {
        if !policy.get_FirewallEnabled(kind)?.as_bool() {
            return Ok(None);
        }
        if policy.get_BlockAllInboundTraffic(kind)?.as_bool() {
            return Ok(Some(Wall::Everything));
        }
        let found = Found::among(all_rules(&policy.Rules()?)?, port, profile);
        let open = found.lets_us_in || policy.get_DefaultInboundAction(kind)? == NET_FW_ACTION_ALLOW;
        let managed = policy.LocalPolicyModifyState()? == NET_FW_MODIFY_STATE_GP_OVERRIDE;
        Ok(match found {
            Found { against_all: Some(name), .. } => Some(Wall::Rule(name)),
            _ if !open && (managed || profile & PROFILES == 0) => Some(Wall::Company),
            Found { against_us: true, .. } => Some(Wall::AgainstUs),
            _ if open => None,
            _ => Some(Wall::NoRule),
        })
    }
}

/// What the rules together say. One that blocks counts more than any that allow.
#[derive(Default)]
struct Found {
    lets_us_in: bool,
    against_us: bool,
    against_all: Option<String>,
}

impl Found {
    fn among(rules: impl Iterator<Item = INetFwRule>, port: u16, profile: i32) -> Self {
        let mut found = Self::default();
        for rule in rules {
            // One that can't be read is taken for one that has nothing to do with us.
            match reach(&rule, port, profile).unwrap_or(None) {
                Some((NET_FW_ACTION_ALLOW, Whom::Us)) => found.lets_us_in = true,
                Some((NET_FW_ACTION_BLOCK, Whom::Us)) => found.against_us = true,
                Some((NET_FW_ACTION_BLOCK, Whom::Everyone)) => {
                    found.against_all = unsafe { rule.Name() }.ok().map(text);
                }
                _ => {}
            }
        }
        found
    }
}

enum Whom {
    Us,
    Everyone,
}

/// Whether this rule decides about phones that come to this port on a network of this kind.
fn reach(rule: &INetFwRule, port: u16, profile: i32) -> Result<Option<(NET_FW_ACTION, Whom)>> {
    unsafe {
        // The cheap questions first: there are hundreds of rules.
        if rule.Direction()? != NET_FW_RULE_DIR_IN || !rule.Enabled()?.as_bool() || rule.Profiles()? & profile == 0 {
            return Ok(None);
        }
        let Some(whom) = whom(rule)? else { return Ok(None) };
        let (protocol, from) = (rule.Protocol()?, text(rule.RemoteAddresses()?));
        let near = from.is_empty() || from.split(',').any(|from| ["*", "LocalSubnet"].contains(&from.trim()));
        let ports = if protocol == 6 { text(rule.LocalPorts()?) } else { String::new() };
        let ours = [6, 256].contains(&protocol) && near && includes(&ports, port);
        Ok(if ours { Some((rule.Action()?, whom)) } else { None })
    }
}

/// None if the rule is about another program, one from the Microsoft Store, or a service.
fn whom(rule: &INetFwRule) -> Result<Option<Whom>> {
    unsafe {
        let program = rule.ApplicationName()?;
        if !program.is_empty() {
            return Ok(is_this_program(&program).then_some(Whom::Us));
        }
        let every_way = text(rule.InterfaceTypes()?).eq_ignore_ascii_case("All");
        let from_store = rule.cast::<INetFwRule3>().and_then(|rule| rule.LocalAppPackageId()).is_ok_and(|id| !id.is_empty());
        Ok((every_way && !from_store && rule.ServiceName()?.is_empty()).then_some(Whom::Everyone))
    }
}

fn is_this_program(path: &BSTR) -> bool {
    let mut whole = [0u16; 1024];
    let length = unsafe { ExpandEnvironmentStringsW(&HSTRING::from_wide(path), Some(&mut whole)) } as usize;
    let whole = String::from_utf16_lossy(&whole[..length.saturating_sub(1).min(whole.len())]);
    whole.to_lowercase() == this_program().to_string_lossy().to_lowercase()
}

/// Whether a rule's ports, like "80, 5000-5010", include this one.
fn includes(ports: &str, port: u16) -> bool {
    let within = |part: &str| {
        let (from, to) = part.split_once('-').unwrap_or((part, part));
        from.trim().parse().is_ok_and(|from: u16| from <= port) && to.trim().parse().is_ok_and(|to: u16| port <= to)
    };
    ports.is_empty() || ports.split(',').any(|part| part.trim() == "*" || within(part))
}

fn all_rules(rules: &INetFwRules) -> Result<impl Iterator<Item = INetFwRule> + use<>> {
    let list: IEnumVARIANT = unsafe { rules._NewEnum()? }.cast()?;
    Ok(std::iter::from_fn(move || {
        let (mut next, mut got) = ([VARIANT::default()], 0);
        unsafe { list.Next(&mut next, &mut got) }.ok().ok()?;
        if got == 0 { None } else { IDispatch::try_from(&next[0]).ok()?.cast().ok() }
    }))
}

/// Firewalls of other makers that are in charge. Windows can't say whether they let phones in.
pub fn others() -> Vec<String> {
    let read = || -> Result<Vec<String>> {
        unsafe {
            let products: INetFwProducts = CoCreateInstance(&NetFwProducts, None, CLSCTX_INPROC_SERVER)?;
            (0..products.Count()?).map(|at| Ok(text(products.Item(at)?.DisplayName()?))).collect()
        }
    };
    read().unwrap_or_default()
}

/// Only this program, only this port, only devices on the same network.
fn new_rule(port: u16) -> Result<INetFwRule> {
    unsafe {
        let rule: INetFwRule = CoCreateInstance(&NetFwRule, None, CLSCTX_INPROC_SERVER)?;
        rule.SetName(&BSTR::from(name_for(port)))?;
        rule.SetDescription(&BSTR::from("Lets phones on networks you approve reach Phone Drop."))?;
        rule.SetApplicationName(&BSTR::from(this_program().to_string_lossy().as_ref()))?;
        rule.SetProtocol(6)?; // TCP
        rule.SetLocalPorts(&BSTR::from(port.to_string()))?;
        rule.SetRemoteAddresses(&BSTR::from("LocalSubnet"))?;
        rule.SetDirection(NET_FW_RULE_DIR_IN)?;
        rule.SetProfiles(PROFILES)?;
        rule.SetAction(NET_FW_ACTION_ALLOW)?;
        rule.SetEnabled(VARIANT_TRUE)?;
        Ok(rule)
    }
}

/// Two people on this computer have a port each, and so a rule each.
fn name_for(port: u16) -> String {
    if port == ports::USUAL { NAME.into() } else { format!("{NAME} {port}") }
}

/// Needs administrator rights.
pub fn add_rule(port: u16) -> Result<()> {
    let (rules, rule) = (unsafe { policy()?.Rules()? }, new_rule(port)?);
    let port_of = |name: &str| name.strip_prefix(NAME)?.trim().parse().ok().or((name == NAME).then_some(ports::USUAL));
    for name in names(&rules)? {
        // From a port that isn't used any more. Somebody else's Phone Drop keeps its own.
        if port_of(&name).is_some_and(|old| old == port || !ports::has_phone_drop(old)) {
            remove_from(&rules, &name);
        }
    }
    unsafe { rules.Add(&rule)? };
    for rule in all_rules(&rules)? {
        let _ = turn_off_if_against_us(&rule);
    }
    Ok(())
}

/// Only turned off, so nothing is lost.
fn turn_off_if_against_us(rule: &INetFwRule) -> Result<()> {
    unsafe {
        let blocks =
            rule.Action()? == NET_FW_ACTION_BLOCK && rule.Direction()? == NET_FW_RULE_DIR_IN && rule.Enabled()?.as_bool();
        if blocks && is_this_program(&rule.ApplicationName()?) { rule.SetEnabled(VARIANT_FALSE) } else { Ok(()) }
    }
}

/// Needs administrator rights.
pub fn remove_rule() -> Result<()> {
    let rules = unsafe { policy()?.Rules()? };
    names(&rules)?.iter().for_each(|name| remove_from(&rules, name));
    Ok(())
}

/// The names of our own rules.
fn names(rules: &INetFwRules) -> Result<Vec<String>> {
    let names = all_rules(rules)?.filter_map(|rule| Some(text(unsafe { rule.Name() }.ok()?)));
    Ok(names.filter(|name| name.starts_with(NAME)).collect())
}

fn remove_from(rules: &INetFwRules, name: &str) {
    let name = BSTR::from(name);
    // There may be several of the same name; removing only takes one.
    for _ in 0..10 {
        if unsafe { rules.Item(&name).is_err() || rules.Remove(&name).is_err() } {
            break;
        }
    }
}

/// Has Windows ask the person for permission, then adds the rule. Waits for the answer.
pub fn ask(port: u16) -> bool {
    let (program, arguments) =
        (HSTRING::from(this_program().as_os_str()), HSTRING::from(format!("--allow-phones --port {port}")));
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS,
        lpVerb: w!("runas"),
        lpFile: PCWSTR(program.as_ptr()),
        lpParameters: PCWSTR(arguments.as_ptr()),
        nShow: SW_HIDE.0,
        ..Default::default()
    };
    unsafe {
        if ShellExecuteExW(&mut info).is_err() || info.hProcess.is_invalid() {
            return false; // they said no
        }
        WaitForSingleObject(info.hProcess, INFINITE);
        let mut code = 1;
        let answered = GetExitCodeProcess(info.hProcess, &mut code).is_ok();
        let _ = CloseHandle(info.hProcess);
        answered && code == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};

    /// Like the one Windows makes when its question is cancelled.
    fn against(program: &str) -> INetFwRule {
        let rule = new_rule(1).unwrap();
        unsafe {
            rule.SetName(&BSTR::from("phonedrop.exe")).unwrap();
            rule.SetApplicationName(&BSTR::from(program)).unwrap();
            rule.SetLocalPorts(&BSTR::from("*")).unwrap();
            rule.SetRemoteAddresses(&BSTR::from("*")).unwrap();
            rule.SetProfiles(PUBLIC).unwrap();
            rule.SetAction(NET_FW_ACTION_BLOCK).unwrap();
        }
        rule
    }

    /// Only builds rules; adding them is for the person to allow.
    #[test]
    fn rules_are_understood() {
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        let us = this_program().to_string_lossy().to_uppercase();
        let ask = |rules: &[INetFwRule], port, profile| Found::among(rules.iter().cloned(), port, profile);
        let ours = new_rule(8765).unwrap();
        assert_eq!(text(unsafe { ours.RemoteAddresses() }.unwrap()), "LocalSubnet");
        for (port, profile, open) in [(8765, HOME, true), (8765, PUBLIC, true), (8766, PUBLIC, false), (8765, COMPANY, false)] {
            assert_eq!(ask(std::slice::from_ref(&ours), port, profile).lets_us_in, open, "{port} {profile}");
        }
        let found = ask(&[ours.clone(), against(&us)], 8765, PUBLIC);
        assert!(found.lets_us_in && found.against_us && found.against_all.is_none());
        assert!(!ask(&[against(&us)], 8765, HOME).against_us, "it is only for public networks");
        assert!(!ask(&[against("C:\\Other\\PhoneDrop.exe")], 8765, PUBLIC).against_us, "another copy");

        let everyone = against(&us);
        let with = |change: &dyn Fn(&INetFwRule) -> Result<()>| {
            change(&everyone).unwrap();
            ask(std::slice::from_ref(&everyone), 8765, PUBLIC).against_all
        };
        unsafe {
            assert_eq!(with(&|rule| rule.SetApplicationName(&BSTR::new())).as_deref(), Some("phonedrop.exe"));
            assert_eq!(with(&|rule| rule.SetRemoteAddresses(&BSTR::from("10.9.8.7"))), None, "one other device");
            assert!(with(&|rule| rule.SetRemoteAddresses(&BSTR::from("LocalSubnet"))).is_some());
            assert_eq!(with(&|rule| rule.SetLocalPorts(&BSTR::from("80,9000-9100"))), None);
            assert!(with(&|rule| rule.SetLocalPorts(&BSTR::from("80,8000-9000"))).is_some());
            assert_eq!(with(&|rule| rule.SetServiceName(&BSTR::from("Spooler"))), None, "one service");
            assert_eq!(with(&|rule| rule.SetEnabled(VARIANT_FALSE)), None);
        }
    }

    #[test]
    fn this_computer_is_asked() {
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        let start = std::time::Instant::now();
        let answer = [COMPANY, HOME, PUBLIC].map(|profile| wall(8765, profile).unwrap());
        println!("company, home and public: {answer:?}, asked in {:?}; others: {:?}", start.elapsed() / 3, others());
        assert!(all_rules(&unsafe { policy().unwrap().Rules() }.unwrap()).unwrap().count() > 10);
    }
}
